import { z } from 'zod';
import { CredentialRefusedError } from '@listen-fire/module-kit/adapter_protocol';
import { RetriesExhaustedError, isPolicyRefusal, isRead, retryingFetch, type RetryFetchOptions } from '@listen-fire/module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError, WriteRefusedError } from '@listen-fire/module-kit/write_outcome';

import { logger } from '@listen-fire/engine/public/log';
import { Queue } from '@listen-fire/engine/public/queue';

import { DEFAULT_AIRTABLE_SETTINGS, type AirtableSettings } from './settings';

const SECOND = 1000;
const MINUTE = 60 * SECOND;

async function parseJsonResponse(response: Response, serviceName: string): Promise<unknown> {
  const text = await response.text();
  try {
    return JSON.parse(text);
  } catch {
    logger.error(`${serviceName} returned non-JSON response`, { status: response.status, body: text });
    throw new Error(`${serviceName} returned non-JSON response (${response.status}): ${text.slice(0, 200)}`);
  }
}

// Only a transient failure (429, 5xx, a network error) is sent again, and
// within a total waiting budget, so a call ends in a named failure rather than
// an open-ended wait. Airtable documents a 30 s penalty after a 429; the
// budget holds one of those.
const RETRY = {
  baseDelayMs: 1 * SECOND,
  maxDelayMs: 8 * SECOND,
  rateLimitWaitMs: 30 * SECOND,
} as const;

/** Airtable answered with a status sending the request again cannot change
 *  (a 403, a 404, a 422, …). */
export class AirtableRequestError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = 'AirtableRequestError';
  }
}

/** Airtable's refusal of a select value that is none of the field's choices
 *  (`typecast` is not set, so it will not make one). Only the client's record
 *  writes know which table it was for, so they turn it into a refusal. */
const UNKNOWN_SELECT_OPTION = 'INVALID_MULTIPLE_CHOICE_OPTIONS';

class UnknownSelectOptionAnswer extends WriteNotAppliedError {
  constructor(
    message: string,
    readonly airtableMessage: string,
    options: { status: number },
  ) {
    super(message, options);
  }
}

/** The kind of the refusal a write with an unknown select option is turned into; the type declares it (`schema_catalog.ts`). */
export const UNKNOWN_OPTION_KIND = 'UnknownOption';

const errorAnswerParser = z.object({ error: z.object({ type: z.unknown().optional(), message: z.unknown().optional() }).optional() });

function unknownSelectOptionMessage(body: string): string | undefined {
  let answered: unknown;
  try {
    answered = JSON.parse(body);
  } catch {
    return undefined;
  }
  const parsed = errorAnswerParser.safeParse(answered);
  if (!parsed.success || parsed.data.error?.type !== UNKNOWN_SELECT_OPTION) return undefined;
  const { message } = parsed.data.error;
  return typeof message === 'string' ? message : '';
}

const selectOptionsParser = z.object({ choices: z.array(z.object({ name: z.unknown().optional() })) });

/** The first select field of `fields` whose written value is none of the
 *  field's choices, and that value: worked out from the table's schema, never
 *  from the words of Airtable's message. */
function unknownSelectOption(table: { fields: readonly { id: string; name: string; type?: string; options?: unknown }[] }, fields: Record<string, unknown>): { Field: string; Option: string } | undefined {
  for (const [key, value] of Object.entries(fields)) {
    const meta = table.fields.find((f) => f.id === key || f.name === key);
    if (meta?.type !== 'singleSelect' && meta?.type !== 'multipleSelects') continue;
    const options = selectOptionsParser.safeParse(meta.options);
    if (!options.success) continue;
    const names = new Set(options.data.choices.map((c) => c.name));
    const written = Array.isArray(value) ? value : [value];
    const option = written.find((w): w is string => typeof w === 'string' && !names.has(w));
    if (option !== undefined) return { Field: meta.name, Option: option };
  }
  return undefined;
}

async function bodyText(response: Response): Promise<string> {
  return (await response.text().catch(() => '')).slice(0, 300);
}

const airtableCredsParser = z.object({
  accessToken: z.string(),
  refreshToken: z.string(),
  accessTokenExpiresAt: z.string().datetime(),
  refreshTokenExpiresAt: z.string().datetime(),
  baseUrl: z.string().url().optional(),
});

const listBasesResponseParser = z.object({
  bases: z.array(
    z.object({
      id: z.string(),
      name: z.string(),
    }),
  ),
  offset: z.string().optional(),
});

const fieldParser = z.object({
  id: z.string(),
  name: z.string(),
  type: z
    .enum([
      'singleLineText',
      'email',
      'url',
      'multilineText',
      'number',
      'percent',
      'currency',
      'singleSelect',
      'multipleSelects',
      'singleCollaborator',
      'multipleCollaborators',
      'multipleRecordLinks',
      'date',
      'dateTime',
      'phoneNumber',
      'multipleAttachments',
      'checkbox',
      'formula',
      'createdTime',
      'rollup',
      'count',
      'lookup',
      'multipleLookupValues',
      'autoNumber',
      'barcode',
      'rating',
      'richText',
      'duration',
      'lastModifiedTime',
      'button',
      'createdBy',
      'lastModifiedBy',
      'externalSyncSource',
      'aiText',
    ])
    .optional(),
  description: z.string().optional(),
  options: z.unknown().optional(),
});

// TODO: parse out various option types for each field type
const listTablesResponseParser = z.object({
  tables: z.array(
    z.object({
      id: z.string(),
      name: z.string(),
      primaryFieldId: z.string(),
      fields: z.array(fieldParser),
      description: z.string().optional(),
    }),
  ),
});

const listRecordsResponseParser = z.object({
  records: z.array(
    z.object({
      id: z.string(),
      fields: z.record(z.string(), z.unknown()),
      createdTime: z.string().datetime(),
    }),
  ),
  offset: z.string().optional(),
});

const recordResponseParser = z.object({
  id: z.string(),
  fields: z.record(z.string(), z.unknown()).optional(),
  createdTime: z.string().optional(),
});

const deleteRecordResponseParser = z.object({
  id: z.string(),
  deleted: z.boolean(),
});

// ── Webhook management (notify-then-pull source triggers) ───────────────────
// Airtable webhooks are per-BASE and (optionally) scoped to one table via
// `recordChangeScope`. The create call is the ONLY moment `macSecretBase64` is
// returned — it must be persisted immediately or inbound signatures can never
// be verified again.

const createWebhookResponseParser = z.object({
  id: z.string(),
  macSecretBase64: z.string(),
  expirationTime: z.string().optional(),
});

/** What every webhook asks Airtable to carry beside a change. Previous cell
 *  values, so an event can say what a field held before and a listen can fire
 *  on a field BECOMING a value; every field's current value, so the event's
 *  `Record` is the whole row and not just the cells that changed. A webhook
 *  whose specification lacks any of these is registered anew
 *  (`asksForWebhookIncludes`). */
export const WEBHOOK_INCLUDES = { includePreviousCellValues: true, includeCellValuesInFieldIds: 'all' } as const;

/** Whether a webhook's specification asks for every one of `WEBHOOK_INCLUDES`. */
export function asksForWebhookIncludes(specification: unknown): boolean {
  const includes = z
    .object({ options: z.object({ includes: z.record(z.string(), z.unknown()).optional() }).passthrough() })
    .passthrough()
    .safeParse(specification);
  const held = includes.success ? (includes.data.options.includes ?? {}) : {};
  return Object.entries(WEBHOOK_INCLUDES).every(([key, value]) => held[key] === value);
}

const listWebhooksResponseParser = z
  .object({ webhooks: z.array(z.object({ id: z.string(), notificationUrl: z.string().nullable().optional(), specification: z.unknown().optional() }).passthrough()) })
  .passthrough();

const refreshWebhookResponseParser = z
  .object({ expirationTime: z.string().optional() })
  .passthrough();

// One record change inside a payload. Airtable keys cell values by field ID
// (`fldXXX`), and an UPDATE nests them under `current` (the changed fields'
// new values), `previous` (their old values) and `unchanged` (every other
// field's value), the last two sent because the webhook asks for them; a
// CREATE carries them flat. `passthrough` keeps the shape tolerant of
// Airtable's optional extras.
const webhookCellsParser = z
  .object({ cellValuesByFieldId: z.record(z.string(), z.unknown()).optional() })
  .passthrough();

const webhookRecordChangeParser = z
  .object({
    current: webhookCellsParser.optional(),
    previous: webhookCellsParser.optional(),
    unchanged: webhookCellsParser.optional(),
    cellValuesByFieldId: z.record(z.string(), z.unknown()).optional(),
    createdTime: z.string().optional(),
  })
  .passthrough();

// A table's metadata as a `tableMetadata` webhook reports it.
const webhookTableMetadataParser = z.object({ name: z.string().optional(), description: z.string().optional() }).passthrough();

const webhookPayloadParser = z
  .object({
    timestamp: z.string().optional(),
    // The base's transaction the payload records: unique within the base.
    baseTransactionNumber: z.number().optional(),
    actionMetadata: z
      .object({ source: z.string().optional() })
      .passthrough()
      .optional(),
    changedTablesById: z
      .record(
        z.string(),
        z
          .object({
            createdRecordsById: z.record(z.string(), webhookRecordChangeParser).optional(),
            changedRecordsById: z.record(z.string(), webhookRecordChangeParser).optional(),
            destroyedRecordIds: z.array(z.string()).optional(),
            // A table renamed or redescribed (`tableMetadata`).
            changedMetadata: z
              .object({ current: webhookTableMetadataParser.optional(), previous: webhookTableMetadataParser.optional() })
              .passthrough()
              .optional(),
          })
          .passthrough(),
      )
      .optional(),
    // Tables created and removed (`tableMetadata`).
    createdTablesById: z.record(z.string(), z.object({ metadata: webhookTableMetadataParser.optional() }).passthrough()).optional(),
    destroyedTableIds: z.array(z.string()).optional(),
  })
  .passthrough();

const listPayloadsResponseParser = z.object({
  payloads: z.array(webhookPayloadParser),
  // The cursor to pass on the NEXT pull to resume past this page.
  cursor: z.number(),
  mightHaveMore: z.boolean(),
});

export type AirtableWebhookPayload = z.infer<typeof webhookPayloadParser>;
export type AirtableListPayloadsResult = z.infer<typeof listPayloadsResponseParser>;

/** Where a client's access token comes from, and who refreshes it: the host
 *  of a module (its credential), or the platform's own pipelines (the row). */
export interface AirtableTokens {
  /** The access token to send now. */
  accessToken(): Promise<string>;
  /** Airtable refused the token: refresh it, so the next call sends a new one. */
  refresh(): Promise<void>;
}

class AirtableAPIClient {
  /** The install's numbers: the catalog and the webhook drain read theirs from the client they are given. */
  readonly settings: AirtableSettings;
  private readonly tokens: AirtableTokens;
  private baseUrl: string;
  private readonly fetchImpl: typeof fetch;

  private rateLimitQueue = new Queue<unknown>({ concurrency: 4 });

  private refreshPromise: Promise<void> | null = null;
  private refreshedAt: Date | null = null;

  constructor(input: { tokens: AirtableTokens; baseUrl?: string; fetch?: typeof fetch; retry?: Pick<RetryFetchOptions, 'sleep' | 'random'>; settings?: AirtableSettings }) {
    this.settings = input.settings ?? DEFAULT_AIRTABLE_SETTINGS;
    this.tokens = input.tokens;
    this.baseUrl = input.baseUrl ?? 'https://api.airtable.com';
    this.fetchImpl = retryingFetch(input.fetch ?? fetch, {
      ...RETRY,
      attempts: this.settings.retryAttempts,
      budgetMs: this.settings.retryBudgetSeconds * SECOND,
      ...input.retry,
      onRetry: ({ attempt, of, waitMs, because }) => logger.info(`Retrying Airtable request in ${waitMs / SECOND}s (attempt ${attempt} of ${of}): ${because}`),
    });
  }

  private async handleTokenRefresh() {
    if (!this.refreshPromise) {
      logger.info('[AIRTABLE] REFRESHSING CREDS');
      this.refreshedAt = new Date();
      // Otherwise, start a new one
      this.refreshPromise = (async () => {
        try {
          await this.tokens.refresh();
        } catch (e) {
          logger.error(e);
        } finally {
          this.refreshPromise = null; // release the lock
        }
      })();
    }

    await this.refreshPromise;
    logger.info('[AIRTABLE] REFRESH COMPLETED', this.refreshedAt);
  }

  /** Airtable refused `refused`: the token a second try would send, when a
   *  refresh (this call's, or one already under way) produced a different
   *  one. A refresh runs at most once per five minutes across this client. */
  private async tokenAfterRefusal(refused: string): Promise<string | undefined> {
    if (this.refreshPromise) {
      await this.refreshPromise;
    } else if (!this.refreshedAt || Date.now() > this.refreshedAt.getTime() + 5 * MINUTE) {
      await this.handleTokenRefresh();
    }
    const token = await this.tokens.accessToken();
    return token === refused ? undefined : token;
  }

  private async fetch<T = unknown, U = unknown>({
    route,
    method,
    body,
    formData,
    query,
    responseValidator,
  }: {
    route: string;
    method: string;
    body?: U;
    formData?: FormData;
    query?: Record<string, string>;
    responseValidator?: z.ZodType<T>;
    payloadValidator?: z.ZodType<U>;
  }): Promise<T> {
    const url = new URL(this.baseUrl + route);
    if (query) {
      Object.entries(query).forEach(([key, value]) => url.searchParams.append(key, value));
    }

    logger.info(url.toString());

    const serializedBody = body ? JSON.stringify(body) : formData;
    if (body && (method === 'POST' || method === 'PATCH')) {
      logger.info(`[Airtable] ${method} ${url.pathname} body: ${serializedBody}`);
    }
    const write = !isRead(method, url.href, {});
    const send = async (token: string): Promise<Response> => {
      const headers: Record<string, string> = { Authorization: 'Bearer ' + token };
      if (body) {
        headers['Content-Type'] = 'application/json';
      }
      try {
        return await this.fetchImpl(url, { method, headers, body: serializedBody });
      } catch (e) {
        // The cause keeps a write error's code: the protocol looks for it down the cause chain.
        if (e instanceof RetriesExhaustedError || e instanceof WriteNotAppliedError || e instanceof WriteMayHaveAppliedError) {
          const raise = e instanceof RetriesExhaustedError ? ' (raise the settings retry_attempts and retry_budget_seconds)' : '';
          throw new Error(`Airtable ${method} ${url.pathname} failed: ${e.message}${raise}`, { cause: e });
        }
        // The host refused to send it, so Airtable never saw it.
        if (write && isPolicyRefusal(e)) {
          throw new WriteNotAppliedError(`Airtable ${method} ${url.pathname} was not sent: ${e instanceof Error ? e.message : String(e)}; the write was not applied`, { cause: e });
        }
        throw e;
      }
    };

    return this.rateLimitQueue.enqueue(async () => {
      let token = await this.tokens.accessToken();
      let response = await send(token);
      if (response.status === 401) {
        const refreshed = await this.tokenAfterRefusal(token);
        if (refreshed !== undefined) {
          token = refreshed;
          response = await send(token);
        }
      }

      if (response.status === 401) {
        throw new CredentialRefusedError(
          `Airtable refused the access token (HTTP 401) to ${method} ${url.pathname}: ${await bodyText(response)}. Reconnect the Airtable credential, or replace its access_token.`,
        );
      }
      if (response.status >= 400) {
        logger.info({ status: response.status, refreshedAt: this.refreshedAt });
        const answered = await response.text().catch(() => '');
        const message = `Airtable answered HTTP ${response.status} (${response.statusText}) to ${method} ${url.pathname}: ${answered.slice(0, 300)}`;
        if (!write) throw new AirtableRequestError(response.status, message);
        // Airtable checks a write whole before it changes anything, so a refusal (4xx) applied none of it; the
        // retry helper has already stopped any transient answer, which leaves only a status that does not say.
        if (response.status === 422) {
          const airtableMessage = unknownSelectOptionMessage(answered);
          if (airtableMessage !== undefined) throw new UnknownSelectOptionAnswer(`${message}; the write was not applied`, airtableMessage, { status: response.status });
        }
        if (response.status < 500) throw new WriteNotAppliedError(`${message}; the write was not applied`, { status: response.status });
        throw new WriteMayHaveAppliedError(`${message}; the write may have been applied`, { status: response.status });
      }

      if (responseValidator) {
        try {
          const json = await parseJsonResponse(response, 'Airtable');
          try {
            return responseValidator.parse(json);
          } catch (e) {
            logger.error(json);
            throw e;
          }
        } catch (e) {
          // Airtable answered below 400, so it took the write: only its answer is unknown.
          if (write) throw new WriteMayHaveAppliedError(`Airtable took ${method} ${url.pathname}, but its answer could not be read: ${e instanceof Error ? e.message : String(e)}; the write may have been applied`, { cause: e });
          throw e;
        }
      }

      return null as T;
    }) as Promise<T>;
  }

  async listBases(): Promise<{ id: string; name: string }[]> {
    const { bases } = await this.fetch({
      route: '/v0/meta/bases',
      method: 'GET',
      responseValidator: listBasesResponseParser,
    });

    return bases;
  }

  async listTables({ baseId }: { baseId: string }) {
    const { tables } = await this.fetch({
      route: `/v0/meta/bases/${baseId}/tables`,
      method: 'GET',
      responseValidator: listTablesResponseParser,
    });

    return tables;
  }

  async createRecord({
    baseId,
    tableId,
    fields,
  }: {
    baseId: string;
    tableId: string;
    fields: Record<string, unknown>;
  }) {
    return this.refusingUnknownOption({ baseId, tableId, fields }, () =>
      this.fetch({
        route: `/v0/${baseId}/${tableId}`,
        method: 'POST',
        body: { fields },
        responseValidator: recordResponseParser,
      }),
    );
  }

  /** Turns Airtable's refusal of an unknown select option into a refusal a
   *  program may handle, when the table's schema says which field and option
   *  it was; otherwise the write stays a plain write that was not applied. */
  private async refusingUnknownOption<T>(write: { baseId: string; tableId: string; fields: Record<string, unknown> }, send: () => Promise<T>): Promise<T> {
    try {
      return await send();
    } catch (e) {
      if (!(e instanceof UnknownSelectOptionAnswer)) throw e;
      const table = (await this.listTables({ baseId: write.baseId }).catch(() => [])).find((t) => t.id === write.tableId);
      const found = table === undefined ? undefined : unknownSelectOption(table, write.fields);
      if (found === undefined) throw e;
      throw new WriteRefusedError({ kind: UNKNOWN_OPTION_KIND, message: e.airtableMessage || e.message, fields: found }, { cause: e, status: e.status });
    }
  }

  async updateRecord({
    baseId,
    tableId,
    recordId,
    fields,
  }: {
    baseId: string;
    tableId: string;
    recordId: string;
    fields: Record<string, unknown>;
  }) {
    return this.refusingUnknownOption({ baseId, tableId, fields }, () =>
      this.fetch({
        route: `/v0/${baseId}/${tableId}/${recordId}`,
        method: 'PATCH',
        body: { fields },
        responseValidator: recordResponseParser,
      }),
    );
  }

  async getRecord({
    baseId,
    tableId,
    recordId,
  }: {
    baseId: string;
    tableId: string;
    recordId: string;
  }) {
    return this.fetch({
      route: `/v0/${baseId}/${tableId}/${recordId}`,
      method: 'GET',
      responseValidator: recordResponseParser,
    });
  }

  async deleteRecord({
    baseId,
    tableId,
    recordId,
  }: {
    baseId: string;
    tableId: string;
    recordId: string;
  }): Promise<{ id: string; deleted: boolean }> {
    return this.fetch({
      route: `/v0/${baseId}/${tableId}/${recordId}`,
      method: 'DELETE',
      responseValidator: deleteRecordResponseParser,
    });
  }

  async listRecords({
    baseId,
    tableId,
    fieldId,
    filterByFormula,
  }: {
    baseId: string;
    tableId: string;
    fieldId?: string;
    filterByFormula?: string;
  }) {
    let offset: string | undefined = undefined;
    const records = [];
    do {
      const params: Record<string, string> = {};
      if (offset) {
        params.offset = offset;
      }
      if (fieldId) {
        params['fields[]'] = fieldId;
      }
      if (filterByFormula) {
        params.filterByFormula = filterByFormula;
      }

      const result: z.infer<typeof listRecordsResponseParser> = await this.fetch({
        route: `/v0/${baseId}/${tableId}`,
        method: 'GET',
        query: params,
        responseValidator: listRecordsResponseParser,
      });

      records.push(...result.records);
      offset = result.offset;
    } while (offset);

    return records;
  }

  // -- Webhook management --

  /** Register a per-base webhook, over every table of the base (no
   *  `recordChangeScope`). `dataTypes` says what it is told of: the rows
   *  (`tableData`, the default, for the tables' `Changes`) or the base's
   *  tables themselves (`tableMetadata`, for its `Tables`); `changeTypes` is
   *  the Airtable-native selection (`add` / `update` / `remove`). The
   *  returned `macSecretBase64` is issued ONCE here; persist it immediately. */
  async createWebhook({
    baseId,
    notificationUrl,
    changeTypes,
    dataTypes,
  }: {
    baseId: string;
    notificationUrl: string;
    changeTypes: string[];
    /** What the webhook is told of: the base's rows (`tableData`, the
     *  default), or its tables themselves (`tableMetadata`). */
    dataTypes?: ('tableData' | 'tableMetadata')[];
  }): Promise<{ webhookId: string; macSecretBase64: string; expirationTime?: string }> {
    const filters: Record<string, unknown> = {
      dataTypes: dataTypes ?? ['tableData'],
      changeTypes,
    };
    const result = await this.fetch({
      route: `/v0/bases/${baseId}/webhooks`,
      method: 'POST',
      body: { notificationUrl, specification: { options: { filters, includes: WEBHOOK_INCLUDES } } },
      responseValidator: createWebhookResponseParser,
    });
    return {
      webhookId: result.id,
      macSecretBase64: result.macSecretBase64,
      ...(result.expirationTime ? { expirationTime: result.expirationTime } : {}),
    };
  }

  /** The base's webhooks, each with the door it notifies and the specification it was created with. */
  async listWebhooks({ baseId }: { baseId: string }): Promise<Array<{ id: string; notificationUrl?: string | null; specification?: unknown }>> {
    const result = await this.fetch({
      route: `/v0/bases/${baseId}/webhooks`,
      method: 'GET',
      responseValidator: listWebhooksResponseParser,
    });
    return result.webhooks;
  }

  async deleteWebhook({ baseId, webhookId }: { baseId: string; webhookId: string }): Promise<void> {
    await this.fetch({
      route: `/v0/bases/${baseId}/webhooks/${webhookId}`,
      method: 'DELETE',
    });
  }

  /** Extend a webhook's life by 7 days (Airtable expires inactive webhooks).
   *  Driven by the refresh worker; returns the new expiration when surfaced. */
  async refreshWebhook({
    baseId,
    webhookId,
  }: {
    baseId: string;
    webhookId: string;
  }): Promise<{ expirationTime?: string }> {
    const result = await this.fetch({
      route: `/v0/bases/${baseId}/webhooks/${webhookId}/refresh`,
      method: 'POST',
      responseValidator: refreshWebhookResponseParser,
    });
    return result.expirationTime ? { expirationTime: result.expirationTime } : {};
  }

  /** Drain a webhook's payload feed from `cursor` (defaults to 1 = from the
   *  beginning). One page per call; the caller loops on `mightHaveMore`,
   *  persisting the returned `cursor` as the resume checkpoint. */
  async listPayloads({
    baseId,
    webhookId,
    cursor,
  }: {
    baseId: string;
    webhookId: string;
    cursor?: number;
  }): Promise<AirtableListPayloadsResult> {
    return this.fetch({
      route: `/v0/bases/${baseId}/webhooks/${webhookId}/payloads`,
      method: 'GET',
      ...(cursor !== undefined ? { query: { cursor: String(cursor) } } : {}),
      responseValidator: listPayloadsResponseParser,
    });
  }
}

export { AirtableAPIClient, airtableCredsParser, fieldParser };
