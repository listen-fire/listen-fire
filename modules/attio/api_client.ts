import { z } from 'zod';

import { logger } from 'movement-engine/public/log';
import { Queue } from 'movement-engine/public/queue';
import {
  AttioAttribute,
  attioAttributeTypeValidator,
  AttioConfigurer,
  KNOWN_ATTIO_ATTRIBUTE_TYPES,
} from './attributes';
import { reportAttioFieldRejected } from './field_rejections';
import { RetriesExhaustedError, declaredRequests, isPolicyRefusal, isRead, retryingFetch, type DeclaredRequests, type RetryFetchOptions } from 'module-kit/retry_fetch';
import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
import { multipartForm, type MultipartForm } from 'module-kit/multipart';
import { fetchWithoutStreamedBodies, type RequestBodySource, type StreamingFetch, type StreamingRequestInit } from 'module-kit/request_body';

import packageJson from './package.json';

/** Attio's own page cap for attribute listings is generous; this is well under
 *  it and keeps a wide object to a couple of round trips. */
const ATTIO_ATTRIBUTE_PAGE_SIZE = 500;
/** A backstop so a server that ignores `offset` can't spin the loop forever. */
const ATTIO_ATTRIBUTE_MAX_OFFSET = 10_000;

type CustomRetryHandler<U> = (options: {
  error: Error;
  body: U;
}) => Promise<{ shouldRetry: true; newBody: U } | { shouldRetry: false }>;

// Attio surfaces a rejected field two ways:
//   • by attribute UUID in the message —
//       `Invalid value supplied for attribute with ID "<uuid>"`
//   • by field SLUG in a structured `validation_errors[].path` —
//       `path: ["data", "values", "<slug>"]` (records) /
//       `["data", "entry_values", "<slug>"]` (list entries), with a generic
//       `message: "Body payload validation error."`
// We accept both so a single bad field is stripped + retried + surfaced
// rather than failing the whole write silently.
const attioValidationErrorParser = z.object({
  status_code: z.literal(400),
  type: z.literal('invalid_request_error'),
  code: z.literal('validation_type'),
  message: z.string(),
  validation_errors: z
    .array(
      z.object({
        path: z.array(z.union([z.string(), z.number()])).optional(),
      }),
    )
    .optional(),
});

/**
 * Pull the rejected field's identifier out of an Attio 400 validation
 * error — an attribute UUID (from the message) or a field slug (from the
 * structured `validation_errors[].path`). Returns null when the error
 * isn't a recognisable per-field validation failure. The retry handler
 * resolves whichever it gets against the request's fields.
 */
export function parseAttributeIdFromError(error: Error): string | null {
  const match = error.message.match(/\{"status_code":400.*?\}$/);
  if (!match) {
    return null;
  }

  try {
    const parsed = JSON.parse(match[0]);
    const result = attioValidationErrorParser.safeParse(parsed);
    if (!result.success) {
      return null;
    }

    // Format 1: attribute UUID named in the message.
    const attributeIdMatch = result.data.message.match(
      /Invalid value supplied for attribute with ID "([^"]+)"/,
    );
    if (attributeIdMatch?.[1]) return attributeIdMatch[1];

    // Format 2: field slug in a `validation_errors[].path`. The field key
    // is the element right after `values` / `entry_values`.
    for (const ve of result.data.validation_errors ?? []) {
      const path = ve.path ?? [];
      const anchor = path.findIndex(
        (seg) => seg === 'values' || seg === 'entry_values',
      );
      const key = anchor >= 0 ? path[anchor + 1] : undefined;
      if (typeof key === 'string' && key.length > 0) return key;
    }
    return null;
  } catch {
    return null;
  }
}

type RecordBody = { data: { values: Record<string, unknown> } };
type ListEntryBody = { data: { entry_values: Record<string, unknown>; [key: string]: unknown } };

/**
 * Attio rejects an explicit `null` for an attribute value (400 `validation_type`,
 * "Invalid input") — it expects the attribute to be omitted instead. On a create
 * there is nothing to clear; on an update, omitting leaves the existing value
 * untouched, which is the safe default when a movement extracted no value. Strip
 * null/undefined before every write so an absent value never 400s. (Intentionally
 * CLEARING a value uses Attio's empty form, e.g. `[]` — a separate, explicit
 * operation, not an extracted null.)
 *
 * Multi-value fields get the same treatment ELEMENT-wise: extraction can leave
 * null holes inside an array (e.g. companies.domains), and Attio 400s on a
 * null element. Nulls are compacted out; an array that held ONLY nulls is
 * omitted like a null scalar — never converted into `[]`, which would read as
 * an intentional clear.
 */
export function omitNullish(fields: Record<string, unknown>): Record<string, unknown> {
  const entries: [string, unknown][] = [];
  for (const [key, value] of Object.entries(fields)) {
    if (value === null || value === undefined) continue;
    if (Array.isArray(value)) {
      const compacted = value.filter((item) => item !== null && item !== undefined);
      if (compacted.length === 0 && value.length > 0) continue;
      entries.push([key, compacted]);
      continue;
    }
    entries.push([key, value]);
  }
  return Object.fromEntries(entries);
}

type FieldValidationRetryHandlerOptions<T extends RecordBody | ListEntryBody> = {
  context: string;
  getFields: (body: T) => Record<string, unknown>;
  setFields: (body: T, fields: Record<string, unknown>) => T;
  lookupApiSlug: (attributeId: string) => Promise<string | null>;
};

function createFieldValidationRetryHandler<T extends RecordBody | ListEntryBody>({
  context,
  getFields,
  setFields,
  lookupApiSlug,
}: FieldValidationRetryHandlerOptions<T>): CustomRetryHandler<T> {
  return async ({ error, body }) => {
    const attributeId = parseAttributeIdFromError(error);
    if (!attributeId) {
      return { shouldRetry: false };
    }

    const currentFields = getFields(body);

    // Check if the fields are keyed by attribute ID directly
    // If so, use the attribute ID; otherwise look up the API slug
    let fieldKey: string;
    if (attributeId in currentFields) {
      fieldKey = attributeId;
    } else {
      const apiSlug = await lookupApiSlug(attributeId);
      if (!apiSlug) {
        logger.warn(`Could not find API slug for attribute ID ${attributeId}`, {
          context,
          attributeId,
          error: error.message,
        });
        return { shouldRetry: false };
      }
      if (!(apiSlug in currentFields)) {
        return { shouldRetry: false };
      }
      fieldKey = apiSlug;
    }

    const fieldValue = currentFields[fieldKey];
    const { [fieldKey]: _, ...remainingFields } = currentFields;

    await reportAttioFieldRejected({ context, fieldKey, attributeId, fieldValue, error: error.message });

    logger.warn(`Removing invalid field ${fieldKey} from Attio request and retrying`, {
      context,
      attributeId,
      fieldKey,
      fieldValue,
      error: error.message,
    });

    return {
      shouldRetry: true,
      newBody: setFields(body, remainingFields),
    };
  };
}

const SECOND = 1000;

function notNull<TValue>(value: TValue | null): value is TValue {
  return value !== null;
}

async function parseJsonResponse(response: Response, serviceName: string): Promise<unknown> {
  const text = await response.text();
  try {
    return JSON.parse(text);
  } catch {
    logger.error(`${serviceName} returned non-JSON response`, { status: response.status, body: text });
    throw new Error(`${serviceName} returned non-JSON response (${response.status}): ${text.slice(0, 200)}`);
  }
}

/** Attio refused a write with a 4xx, so the first attempt did nothing and the retry below may mend the request and send it again.
 *  The retry tells it from the kit's own `WriteNotAppliedError`, which stops a write that was never sent, because only Attio's refusal can be mended. */
export class AttioWriteRefusedError extends WriteNotAppliedError {
  constructor(message: string, options: { status: number }) {
    super(message, options);
    this.name = 'AttioWriteRefusedError';
  }
}

/** What an answer of 400 or more becomes. A read keeps the plain error. A write Attio refused with a 4xx did not apply; a 408 or
 *  a server error says nothing about whether it did. */
function failedAnswer(message: string, options: { status: number; write: boolean }): Error {
  const { status, write } = options;
  if (!write) return new Error(message);
  return status === 408 || status >= 500 ? new WriteMayHaveAppliedError(message, { status }) : new AttioWriteRefusedError(message, { status });
}

/** Runs `request` up to `attempts` times, waiting `startingDelayMs` times `timeMultiple` to the power of the tries so far between them, for as long as `retry` says to. */
async function withBackoff<T>(
  request: () => Promise<T>,
  options: { attempts: number; startingDelayMs: number; timeMultiple: number; retry: (error: unknown, attempt: number) => Promise<boolean> },
): Promise<T> {
  for (let attempt = 1; ; attempt++) {
    try {
      return await request();
    } catch (error) {
      if (!(await options.retry(error, attempt)) || attempt >= options.attempts) throw error;
      const wait = options.startingDelayMs * options.timeMultiple ** (attempt - 1);
      await new Promise<void>((done) => setTimeout(done, wait));
    }
  }
}

const RETRY_LIMIT = 5;
const INITIAL_DELAY = 1 * SECOND;
const TIME_MULTIPLE = 5;

const attioCredsParser = z.object({
  accessToken: z.string(),
  baseUrl: z.string().url().optional(),
  // Cached id of the API token Attio assigns to this access token, captured
  // at credential-creation time. Webhooks fired in response to writes we
  // perform via this access token carry `actor.id === apiTokenId` (and
  // `actor.type === 'api-token'`), which the framework's Layer 14.4
  // echo-recognition uses to drop loops at entry. Optional for backwards
  // compatibility with credentials minted before this capture existed —
  // those fall through to Layer 14.2 (circuit breaker) for loop protection.
  apiTokenId: z.string().optional(),
});

// https://docs.attio.com/rest-api/endpoint-reference/lists/list-all-lists
const listValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    list_id: z.string(),
  }),
  name: z.string(),
  // Slugs of the Attio object types this list scopes to. Returned by
  // Attio as `["companies"]` (array of slugs — not UUIDs, not a single
  // string) because a list can in principle be multi-typed. Used by
  // the TG schema descriptor to surface a list as an outgoing
  // reference on the right record types only.
  parent_object: z.array(z.string()).nullable().optional(),
  // Stable URL slug for the list. Used to build a canonical synthetic
  // typeId — falls back to list_id.
  api_slug: z.string().nullable().optional(),
});

const optionValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    object_id: z.string(),
    attribute_id: z.string(),
    option_id: z.string(),
  }),
  title: z.string(),
  is_archived: z.boolean(),
});

const attributeValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    object_id: z.string(),
    attribute_id: z.string(),
  }),
  api_slug: z.string(),
  title: z.string(),
  description: z.string().nullable(),
  type: attioAttributeTypeValidator,
  is_multiselect: z.boolean(),
  is_unique: z.boolean(),
  is_required: z.boolean(),
  is_writable: z.boolean(),
  is_system_attribute: z.boolean(),
  relationship: z
    .object({
      id: z.object({
        workspace_id: z.string(),
        object_id: z.string(),
        attribute_id: z.string(),
      }),
    })
    .nullable(),
  config: z.object({
    currency: z
      .object({
        currency_code: z
          .enum([
            'ARS',
            'AUD',
            'BRL',
            'BGN',
            'CAD',
            'CLP',
            'CNY',
            'COP',
            'CZK',
            'DKK',
            'EUR',
            'HKD',
            'ISK',
            'INR',
            'ILS',
            'JPY',
            'KRW',
            'MYR',
            'MXN',
            'NTD',
            'NZD',
            'NGN',
            'NOK',
            'XPF',
            'PEN',
            'PHP',
            'PLN',
            'GBP',
            'RWF',
            'SAR',
            'SGD',
            'ZAR',
            'SEK',
            'CHF',
            'AED',
            'UYU',
            'USD',
          ])
          .nullish(),
      })
      .optional(),
    record_reference: z
      .object({
        allowed_object_ids: z.array(z.string()).nullable(),
      })
      .optional(),
  }),
});

const objectValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    object_id: z.string(),
  }),
  singular_noun: z.string().nullable(),
  plural_noun: z.string().nullable(),
  api_slug: z.string().nullable(),
});

const searchValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    object_id: z.string(),
    record_id: z.string(),
  }),
  record_text: z.string(),
});

const recordValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    object_id: z.string(),
    record_id: z.string(),
  }),
  web_url: z.string().optional(),
  created_at: z.string().nullable().optional(),
  values: z.record(z.string(), z.any()),
});

type AttioRecord = z.infer<typeof recordValidator>;

const listEntryValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    list_id: z.string(),
    entry_id: z.string(),
  }),
  entry_values: z.record(z.string(), z.any()),
  parent_record_id: z.string().nullable().optional(),
  // The object slug of the record this entry sits on (`companies`, `people`,
  // …). Attio returns it on every list entry; it's the discriminator that lets
  // the entry hop back up to its typed parent record.
  parent_object: z.string().nullable().optional(),
  created_at: z.string().nullable().optional(),
});

type AttioListEntry = z.infer<typeof listEntryValidator>;

const statusValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    object_id: z.string(),
    attribute_id: z.string(),
    status_id: z.string(),
  }),
  title: z.string(),
  is_archived: z.boolean(),
});

const noteValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    note_id: z.string(),
  }),
});

// Full-shape validators for the GET endpoints. Loose where Attio's
// responses vary or evolve (extra fields ignored by zod's default
// passthrough on objects, but we explicitly accept .nullable() on the
// timestamps that ride through "may be null") — the adapter only reads
// the fields it surfaces in its synthetic schema types.
//
// Sources: docs.attio.com/rest-api — task, note, comment GET endpoints.
const fullNoteValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    note_id: z.string(),
  }),
  parent_object: z.string().nullable().optional(),
  parent_record_id: z.string().nullable().optional(),
  title: z.string().nullable().optional(),
  meeting_id: z.string().nullable().optional(),
  content_plaintext: z.string().nullable().optional(),
  content_markdown: z.string().nullable().optional(),
  created_at: z.string().nullable().optional(),
});

const fullTaskValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    task_id: z.string(),
  }),
  content_plaintext: z.string().nullable().optional(),
  deadline_at: z.string().nullable().optional(),
  is_completed: z.boolean().nullable().optional(),
  completed_at: z.string().nullable().optional(),
  created_at: z.string().nullable().optional(),
});

const fullCommentValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    comment_id: z.string(),
  }),
  thread_id: z.string().nullable().optional(),
  content_plaintext: z.string().nullable().optional(),
  resolved_at: z.string().nullable().optional(),
  created_at: z.string().nullable().optional(),
  // Who wrote the comment — an Attio actor `{ type, id }`, never an email on
  // the wire (the adapter resolves workspace-member ids to emails itself).
  author: z
    .object({
      type: z.string().nullable().optional(),
      id: z.string().nullable().optional(),
    })
    .nullable()
    .optional(),
});

/** A thread of comments (GET /v2/threads). The comments ride INLINE on the
 *  thread — Attio has no list-comments endpoint; threads are the only way to
 *  enumerate a record's or list entry's comments. */
const threadValidator = z.object({
  id: z.object({
    workspace_id: z.string(),
    thread_id: z.string(),
  }),
  comments: z.array(fullCommentValidator),
  created_at: z.string().nullable().optional(),
});

/** One row of GET /v2/files. The endpoint's `data` mixes files, folders and
 *  connected drive items (discriminated by `file_type`); only `file` rows are
 *  Attio-native binaries the download endpoint can stream, so the caller
 *  filters on the discriminator before this validator applies. */
const fileListRowValidator = z.object({
  file_type: z.literal('file'),
  id: z.object({
    workspace_id: z.string(),
    file_id: z.string(),
  }),
  name: z.string().nullable().optional(),
  content_type: z.string().nullable().optional(),
  created_at: z.string().nullable().optional(),
});

const attioUniquenessConflictParser = z.object({
  status_code: z.literal(409),
  type: z.literal('invalid_request_error'),
  code: z.literal('uniqueness_conflict'),
  message: z.string(),
});

/**
 * True when an Attio error is specifically the file-upload name collision
 * (409 `uniqueness_conflict`) — the one case `uploadFile` retries under a
 * suffixed name. Any other error, including a different 409, is a real
 * failure and must propagate as-is.
 */
function isUploadUniquenessConflict(error: Error): boolean {
  const match = error.message.match(/\{"status_code":409.*\}$/);
  if (!match) {
    return false;
  }

  try {
    return attioUniquenessConflictParser.safeParse(JSON.parse(match[0])).success;
  } catch {
    return false;
  }
}

/** A file-upload retry attempt never stacks on a prior suffix — each attempt
 *  suffixes the ORIGINAL name, matching the OS/browser-download convention
 *  (`report.pdf` → `report (1).pdf`, not `report (1) (2).pdf`). A name with
 *  no extension (or only a leading dot, e.g. `.env`) gets the suffix appended
 *  rather than split around a false "extension". */
export function suffixFileName(originalName: string, n: number): string {
  const lastDot = originalName.lastIndexOf('.');
  if (lastDot <= 0) {
    return `${originalName} (${n})`;
  }

  return `${originalName.slice(0, lastDot)} (${n})${originalName.slice(lastDot)}`;
}

// A conflict is resolved by LISTING the record's files rather than probing
// names one re-upload at a time, so this cap only needs to cover the initial
// attempt plus a couple of race backstops (a concurrent upload landing the
// computed name first) — not a long blind search.
const MAX_UPLOAD_ATTEMPTS = 5;
/** Attio takes one uploaded file of at most 50 MB; a file over it is refused before any request. Counted in MiB, as the module counts listen-fire's own file limit. */
export const ATTIO_FILE_LIMIT_BYTES = 50 * 1024 * 1024;

/** The words of an answer that is no file: a refusal Attio wrote, small by nature. Kept out of the download and upload code, which never reads a body as text. */
async function answerText(response: Response): Promise<string | undefined> {
  try {
    return await response.text();
  } catch {
    return undefined;
  }
}

/** The refusal for a file over Attio's limit, the same on every path that would send it. */
export function attioFileTooLarge({ fileName, length }: { fileName: string; length: number }): WriteNotAppliedError | undefined {
  if (length <= ATTIO_FILE_LIMIT_BYTES) return undefined;
  return new WriteNotAppliedError(`Attio takes a file of at most 50 MB: "${fileName}" is ${length} bytes, so nothing was sent.`);
}

export interface AttioClientOptions {
  retry?: RetryFetchOptions;
  /** What every request goes through; the global `fetch` when absent. A component's fetch also takes a source as a request body. */
  fetch?: StreamingFetch;
}

/** A file as an upload sends it: its bytes as a source opened again for each attempt, and their exact length. */
export interface AttioUploadFile {
  source: RequestBodySource;
  length: number;
  contentType: string;
}

class AttioAPIClient implements AttioConfigurer {
  private accessToken: string;
  private baseUrl: string;

  private rateLimitQueue = new Queue<unknown>({ concurrency: 4 });

  private attributeCache: Map<string, AttioAttribute[]> = new Map();

  private workspaceSlugCache: string | null = null;

  // Transient failures (429, 5xx, network) are retried here, so a 429 waits as
  // long as Attio's Retry-After asked and no longer. A read is sent again, a
  // write only when Attio refused it or it never arrived. `withBackoff` below
  // only re-sends a body Attio rejected as invalid, and a read that failed.
  private readonly transportFetch: StreamingFetch;

  private readonly declared: DeclaredRequests;

  constructor(creds: z.infer<typeof attioCredsParser>, options: AttioClientOptions = {}) {
    this.declared = options.retry?.declared ?? declaredRequests(packageJson);
    this.transportFetch = retryingFetch(options.fetch ?? fetchWithoutStreamedBodies((input, init) => fetch(input, init)), { ...options.retry, declared: this.declared });
    this.accessToken = creds.accessToken;
    this.baseUrl = creds.baseUrl ?? 'https://api.attio.com';
  }

  private async lookupApiSlugForAttribute({
    objectId,
    listId,
    attributeId,
  }: {
    objectId?: string;
    listId?: string;
    attributeId: string;
  }): Promise<string | null> {
    const cacheKey = objectId ? `object:${objectId}` : `list:${listId}`;
    let attributes = this.attributeCache.get(cacheKey);

    if (!attributes) {
      attributes = await this.listAttributes({ objectId, listId });
      this.attributeCache.set(cacheKey, attributes);
    }

    const attribute = attributes.find((attr) => attr.id === attributeId);
    return attribute?.apiSlug ?? null;
  }

  async fetch<T = unknown, U = unknown>({
    route,
    method,
    body,
    multipart,
    query,
    responseValidator,
    customRetryHandler,
  }: {
    route: string;
    method: string;
    body?: U;
    multipart?: MultipartForm;
    query?: Record<string, string>;
    responseValidator?: z.ZodType<T>;
    payloadValidator?: z.ZodType<U>;
    customRetryHandler?: CustomRetryHandler<U>;
  }): Promise<T> {
    const url = new URL(this.baseUrl + route);
    if (query) {
      Object.entries(query).forEach(([key, value]) => url.searchParams.append(key, value));
    }
    const headers: Record<string, string> = {
      Authorization: 'Bearer ' + this.accessToken,
    };
    if (body) {
      headers['Content-Type'] = 'application/json';
    }
    if (multipart) Object.assign(headers, multipart.headers);

    logger.info(url.toString());

    let currentBody = body;
    const write = !isRead(method, url.toString(), this.declared);

    return this.rateLimitQueue.enqueue(async () => {
      return withBackoff(
        async (): Promise<T> => {
          const response = await this.transportFetch(url, {
            method,
            headers,
            body: currentBody ? JSON.stringify(currentBody) : multipart?.body,
          });

          if (response.status >= 400) {
            let text;
            try {
              text = await response.text();
            } catch {
              // ignore
            }
            // Surface every Attio 4xx/5xx in the server log — including the
            // request that produced it — so write failures aren't invisible
            // (a retried field-validation error still logs here each attempt;
            // a fatal one is otherwise swallowed by the caller's run record).
            logger.warn(`Attio request failed: ${method} ${route} → ${response.status}`, {
              status: response.status,
              statusText: response.statusText,
              responseBody: text,
              requestBody: currentBody,
            });
            // The host refreshes the credential and calls again, a write too: Attio answered before it did anything.
            if (response.status === 401) throw new CredentialRefusedError(`Attio Error: 401 (${response.statusText}): ${text}. Attio refused the access token: reconnect the @lf/attio credential.`);
            throw failedAnswer(`Attio Error: ${response.status} (${response.statusText}): ${text}`, { status: response.status, write });
          }

          if (responseValidator) {
            try {
              const json = await parseJsonResponse(response, 'Attio');
              try {
                return responseValidator.parse(json);
              } catch (e) {
                logger.error(json);
                throw e;
              }
            } catch (e) {
              // Attio took the write and its answer cannot be read, so sending it again could apply it twice.
              if (write) throw new WriteMayHaveAppliedError(`${method} ${route}: the answer could not be read (${e instanceof Error ? e.message : String(e)}); the write may have been applied`, { cause: e });
              throw e;
            }
          }

          return null as T;
        },
        {
          attempts: RETRY_LIMIT,
          startingDelayMs: INITIAL_DELAY,
          timeMultiple: TIME_MULTIPLE, // 1s, 5s, 25s, 125s between the five tries
          retry: async (e, attempt) => {
            if (e instanceof RetriesExhaustedError || e instanceof WriteMayHaveAppliedError || (e instanceof WriteNotAppliedError && !(e instanceof AttioWriteRefusedError))) {
              // The transport already retried and waited as Attio asked, or
              // stopped a write it could not safely send again.
              return false;
            } else if (e instanceof Error && e.message.includes('401')) {
              // invalid api key
              return false;
            } else if (e instanceof Error && e.message.includes('404')) {
              // invalid api key
              return false;
            }

            if (customRetryHandler && currentBody && e instanceof Error) {
              const result = await customRetryHandler({ error: e, body: currentBody });
              if (result.shouldRetry) {
                currentBody = result.newBody;
                return true;
              } else {
                return false;
              }
            }

            // A write Attio answered, and no handler above could mend, is never
            // sent again: only a refused body is, with its field removed.
            if (write) return false;

            // A 4xx is a DETERMINISTIC client
            // error — the identical request will fail identically, so retrying
            // it just burns the backoff budget (a webhook validation 400 was
            // costing ~85s of pointless retries before surfacing). Only
            // transient failures (5xx / network) are worth a retry. Any
            // retryable 4xx (e.g. field-validation) was already handled by the
            // customRetryHandler above.
            const statusMatch = e instanceof Error ? e.message.match(/Attio Error: (\d{3})/) : null;
            if (statusMatch) {
              const status = Number(statusMatch[1]);
              if (status >= 400 && status < 500) return false;
            }

            if (attempt < RETRY_LIMIT) {
              logger.info(
                `Retrying Attio query in ${
                  (INITIAL_DELAY / SECOND) * TIME_MULTIPLE ** (attempt - 1)
                } seconds: ${url.toString()}`,
                {
                  error: e instanceof Error ? e.message : e,
                },
              );
            }
            return true;
          },
        },
      );
    }) as Promise<T>;
  }

  async listLists(): Promise<
    {
      id: string;
      name: string;
      /** Slugs of Attio objects this list scopes to. Empty when the
       *  list is unscoped or the field was absent. */
      parentObjectSlugs: string[];
      apiSlug: string | null;
    }[]
  > {
    const lists = await this.fetch({
      route: '/v2/lists',
      method: 'GET',
      responseValidator: z.object({
        data: z.array(listValidator),
      }),
    });

    return lists.data.map((list) => ({
      id: list.id.list_id,
      name: list.name,
      parentObjectSlugs: list.parent_object ?? [],
      apiSlug: list.api_slug ?? null,
    }));
  }

  async getWorkspaceSlug(): Promise<string> {
    if (this.workspaceSlugCache) return this.workspaceSlugCache;

    const response = await this.fetch({
      route: '/v2/self',
      method: 'GET',
      responseValidator: z.object({
        workspace_slug: z.string(),
      }),
    });

    this.workspaceSlugCache = response.workspace_slug;
    return response.workspace_slug;
  }

  /**
   * Return the id of the API token Attio assigns to this access token. The
   * caller registers it with `PlatformTokenRegistry.registerToken` so webhook
   * actors of `type: 'api-token'` carrying this id are recognised as our
   * own echoes (Layer 14.4 loop prevention).
   *
   * Attio's `/v2/self` is OAuth-introspection-shaped. The token id is the
   * documented `token` field per https://developer.attio.com/reference/identify;
   * accept a couple of likely shapes to stay resilient to drift. Returns
   * `null` when none of the recognised fields are present — the framework
   * falls through to Layer 14.2 (circuit breaker) in that case.
   */
  async identifyApiTokenId(): Promise<string | null> {
    const response = await this.fetch({
      route: '/v2/self',
      method: 'GET',
      responseValidator: z
        .object({
          token: z.union([z.string(), z.object({ id: z.string() })]).optional(),
          id: z.string().optional(),
        })
        .passthrough(),
    });

    if (typeof response.token === 'string') return response.token;
    if (typeof response.token === 'object' && response.token !== null) {
      return response.token.id;
    }
    if (typeof response.id === 'string') return response.id;
    return null;
  }

  async listObjects(): Promise<{ id: string; name: string; singular: string; slug: string | null }[]> {
    const objects = await this.fetch({
      route: '/v2/objects',
      method: 'GET',
      responseValidator: z.object({
        data: z.array(objectValidator),
      }),
    });

    return objects.data
      .map((object) => {
        const name = object.plural_noun ?? object.singular_noun;
        if (!name) {
          return null;
        }

        return {
          id: object.id.object_id,
          name,
          singular: object.singular_noun ?? name,
          slug: object.api_slug,
        };
      })
      .filter(notNull);
  }

  async listAttributeOptions({
    objectId,
    listId,
    attributeId,
  }: {
    objectId?: string;
    listId?: string;
    attributeId: string;
  }): Promise<{ id: string; name: string }[]> {
    const options = await this.fetch({
      route: `/v2/${objectId ? 'objects' : 'lists'}/${objectId || listId}/attributes/${attributeId}/options`,
      method: 'GET',
      responseValidator: z.object({
        data: z.array(optionValidator),
      }),
    });

    return options.data
      .filter((option) => !option.is_archived)
      .map((option) => ({ id: option.id.option_id, name: option.title }));
  }

  /**
   * Every attribute on an object or list, paged to the end.
   *
   * Attio's `limit` default is unspecified, so this pages explicitly rather
   * than trusting the server's: an unpaginated call returned only the first
   * page, and an attribute past that boundary was invisible to the schema
   * with no error to explain it.
   */
  async listAttributes({
    objectId,
    listId,
  }: {
    objectId?: string;
    listId?: string;
  }): Promise<AttioAttribute[]> {
    const route = `/v2/${objectId ? 'objects' : 'lists'}/${objectId || listId}/attributes`;
    const raw: z.infer<typeof attributeValidator>[] = [];
    for (let offset = 0; ; offset += ATTIO_ATTRIBUTE_PAGE_SIZE) {
      const page = await this.fetch({
        route,
        method: 'GET',
        query: { limit: String(ATTIO_ATTRIBUTE_PAGE_SIZE), offset: String(offset) },
        responseValidator: z.object({
          data: z.array(attributeValidator),
        }),
      });
      raw.push(...page.data);
      if (page.data.length < ATTIO_ATTRIBUTE_PAGE_SIZE) break;
      if (offset >= ATTIO_ATTRIBUTE_MAX_OFFSET) {
        logger.warn(`Attio attribute pagination hit its cap at ${route}`, {
          route,
          fetched: raw.length,
        });
        break;
      }
    }

    // An attribute type we don't map still becomes a (string) field — but say
    // so, or a new Attio type degrades silently and we never learn it exists.
    const unknownTypes = [
      ...new Set(
        raw
          .map((attribute) => attribute.type)
          .filter((type) => !(KNOWN_ATTIO_ATTRIBUTE_TYPES as readonly string[]).includes(type)),
      ),
    ];
    if (unknownTypes.length > 0) {
      logger.warn(`Attio returned unrecognised attribute type(s): ${unknownTypes.join(', ')}`, {
        route,
        unknownTypes,
      });
    }

    return raw.map((attribute) => ({
      id: attribute.id.attribute_id,
      name: attribute.title,
      description: attribute.description,
      type: attribute.type,
      isMulti: attribute.is_multiselect,
      relationshipAttributeId: attribute.relationship?.id?.attribute_id,
      relationshipObjectId: attribute.relationship?.id?.object_id,
      allowedObjectIds: attribute.config.record_reference?.allowed_object_ids ?? undefined,
      isRequired: attribute.is_required,
      isUnique: attribute.is_unique,
      isWritable: attribute.is_writable,
      apiSlug: attribute.api_slug,
    }));
  }

  async listRecordEntries({ objectId, recordId }: { objectId: string; recordId: string }) {
    const results = await this.fetch({
      route: `/v2/objects/${objectId}/records/${recordId}/entries`,
      method: 'GET',
      responseValidator: z.object({
        data: z.array(
          z.object({
            list_id: z.string(),
            entry_id: z.string(),
            created_at: z.string(),
          }),
        ),
      }),
    });

    return results.data.map((record) => ({
      listId: record.list_id,
      entryId: record.entry_id,
      createdAt: record.created_at,
    }));
  }

  buildFilter(filters: Record<string, unknown>) {
    const baseFilter: Record<string, unknown> = {};
    const orFilters: Record<string, unknown>[] = [];
    const additionalFilters: Record<string, unknown>[] = [];
    for (const [key, value] of Object.entries(filters)) {
      if (key.startsWith('$')) {
        additionalFilters.push({ [key]: value });
      } else if (Array.isArray(value)) {
        orFilters.push({ $or: value.map((v) => ({ [key]: v })) });
      } else {
        baseFilter[key] = value;
      }
    }

    const andEntries = [
      Object.keys(baseFilter).length ? baseFilter : null,
      ...orFilters,
      ...additionalFilters,
    ].filter(notNull);

    const filter =
      andEntries.length === 1
        ? andEntries[0]
        : andEntries.length
          ? {
              $and: andEntries,
            }
          : {};

    return filter;
  }

  async filterRecords({
    objectId,
    filters,
  }: {
    objectId: string;
    filters: Record<string, unknown>;
  }) {
    const filter = this.buildFilter(filters);

    const results = await this.fetch({
      route: `/v2/objects/${objectId}/records/query`,
      method: 'POST',
      body: {
        filter,
        limit: 5,
      },
      responseValidator: z.object({
        data: z.array(recordValidator),
      }),
    });

    return results.data.map((record) => ({
      id: record.id.record_id,
    }));
  }

  async filterListEntries({
    listId,
    filters,
  }: {
    listId: string;
    filters: Record<string, unknown>;
  }) {
    const filter = this.buildFilter(filters);

    const results = await this.fetch({
      route: `/v2/lists/${listId}/entries/query`,
      method: 'POST',
      body: {
        filter,
        limit: 5,
      },
      responseValidator: z.object({
        data: z.array(listEntryValidator),
      }),
    });

    return results.data.map((record) => ({
      entryId: record.id.entry_id,
      listId: record.id.list_id,
    }));
  }

  async searchRecords({
    objectId,
    query,
  }: {
    objectId: string;
    query: string;
  }): Promise<{ id: string; text: string }[]> {
    try {
      const results = await this.fetch({
        route: `/v2/objects/records/search`,
        method: 'POST',
        body: {
          query,
          objects: [objectId],
          limit: 5,
          request_as: { type: 'workspace' },
        },
        responseValidator: z.object({
          data: z.array(searchValidator),
        }),
      });

      return results.data.map((result) => ({
        id: result.id.record_id,
        text: result.record_text,
      }));
    } catch (e) {
      // Attio seems to return 404 when there are no hits
      logger.error(e);
      return [];
    }
  }

  async getRecord({ objectId, recordId }: { objectId: string; recordId: string }) {
    const record = await this.fetch({
      route: `/v2/objects/${objectId}/records/${recordId}`,
      method: 'GET',
      responseValidator: z.object({
        data: recordValidator,
      }),
    });

    return record.data;
  }

  async getListEntry({ listId, entryId }: { listId: string; entryId: string }) {
    const record = await this.fetch({
      route: `/v2/lists/${listId}/entries/${entryId}`,
      method: 'GET',
      responseValidator: z.object({
        data: listEntryValidator,
      }),
    });

    return {
      ...record.data,
      values: record.data.entry_values,
    };
  }

  /**
   * Page through the workspace's tasks. `GET /v2/tasks` takes no required
   * filters (verified against Attio's OpenAPI spec), so tasks ARE
   * root-enumerable — this backs the `Task` root collection read. The
   * OPTIONAL `linked_object` + `linked_record_id` filters scope the same
   * endpoint to one record's tasks — that backs `record-[:Tasks]->`.
   */
  async listTasksPage({
    limit,
    offset,
    linkedObject,
    linkedRecordId,
  }: {
    limit: number;
    offset: number;
    linkedObject?: string;
    linkedRecordId?: string;
  }) {
    const response = await this.fetch({
      route: '/v2/tasks',
      method: 'GET',
      query: {
        limit: String(limit),
        offset: String(offset),
        ...(linkedObject !== undefined ? { linked_object: linkedObject } : {}),
        ...(linkedRecordId !== undefined ? { linked_record_id: linkedRecordId } : {}),
      },
      responseValidator: z.object({
        data: z.array(fullTaskValidator),
      }),
    });
    return response.data;
  }

  /**
   * Page through the workspace's notes. `GET /v2/notes` without
   * `parent_object` / `parent_record_id` enumerates every note (both params
   * are optional per Attio's OpenAPI spec; page cap is 50) — this backs the
   * `Note` root collection read. With both filters it enumerates ONE
   * record's notes — that backs `record-[:Notes]->`.
   */
  async listNotesPage({
    limit,
    offset,
    parentObject,
    parentRecordId,
  }: {
    limit: number;
    offset: number;
    parentObject?: string;
    parentRecordId?: string;
  }) {
    const response = await this.fetch({
      route: '/v2/notes',
      method: 'GET',
      query: {
        limit: String(limit),
        offset: String(offset),
        ...(parentObject !== undefined ? { parent_object: parentObject } : {}),
        ...(parentRecordId !== undefined ? { parent_record_id: parentRecordId } : {}),
      },
      responseValidator: z.object({
        data: z.array(fullNoteValidator),
      }),
    });
    return response.data;
  }

  /**
   * Page through the comment threads on a record or list entry —
   * `GET /v2/threads`, scoped by `record_id`+`object` OR `entry_id`+`list`
   * (the only scopes the endpoint documents; there is no workspace-wide
   * thread enumeration in practice for our surface). Each thread carries its
   * comments INLINE (`thread.comments`, sorted by `created_at`) — Attio has
   * no list-comments endpoint, so this is THE read behind
   * `record-[:Comments]->`. Page cap is 50 per the OpenAPI spec.
   */
  async listThreadsPage(input: {
    limit: number;
    offset: number;
    recordId?: string;
    object?: string;
    entryId?: string;
    list?: string;
  }) {
    const response = await this.fetch({
      route: '/v2/threads',
      method: 'GET',
      query: {
        limit: String(input.limit),
        offset: String(input.offset),
        ...(input.recordId !== undefined ? { record_id: input.recordId } : {}),
        ...(input.object !== undefined ? { object: input.object } : {}),
        ...(input.entryId !== undefined ? { entry_id: input.entryId } : {}),
        ...(input.list !== undefined ? { list: input.list } : {}),
      },
      responseValidator: z.object({
        data: z.array(threadValidator),
      }),
    });
    return response.data;
  }

  /**
   * One page of a record's files — `GET /v2/files`, whose `object` +
   * `record_id` params are REQUIRED (verified against the OpenAPI spec: a
   * file exists only on its record, which is why the `Attio File` root is
   * write-only). Cursor-paged. The response mixes files with folders and
   * connected drive items; only `file_type === "file"` rows are Attio-native
   * binaries the download endpoint can stream, so the rest are dropped here.
   */
  async listFilesPage({
    object,
    recordId,
    cursor,
  }: {
    object: string;
    recordId: string;
    cursor?: string;
  }) {
    const response = await this.fetch({
      route: '/v2/files',
      method: 'GET',
      query: {
        object,
        record_id: recordId,
        ...(cursor !== undefined ? { cursor } : {}),
      },
      responseValidator: z.object({
        data: z.array(z.unknown()),
        pagination: z.object({ next_cursor: z.string().nullable() }),
      }),
    });
    const files = response.data.flatMap((row) => {
      const parsed = fileListRowValidator.safeParse(row);
      return parsed.success ? [parsed.data] : [];
    });
    return { files, nextCursor: response.pagination.next_cursor };
  }

  async getTask({ taskId }: { taskId: string }) {
    const response = await this.fetch({
      route: `/v2/tasks/${taskId}`,
      method: 'GET',
      responseValidator: z.object({
        data: fullTaskValidator,
      }),
    });
    return response.data;
  }

  async getNote({ noteId }: { noteId: string }) {
    const response = await this.fetch({
      route: `/v2/notes/${noteId}`,
      method: 'GET',
      responseValidator: z.object({
        data: fullNoteValidator,
      }),
    });
    return response.data;
  }

  async getComment({ commentId }: { commentId: string }) {
    const response = await this.fetch({
      route: `/v2/comments/${commentId}`,
      method: 'GET',
      responseValidator: z.object({
        data: fullCommentValidator,
      }),
    });
    return response.data;
  }

  async updateRecord({
    objectId,
    recordId,
    fields,
  }: {
    objectId: string;
    recordId: string;
    fields: Record<string, unknown>;
  }) {
    const response = await this.fetch({
      route: `/v2/objects/${objectId}/records/${recordId}`,
      method: 'PATCH',
      body: {
        data: {
          values: omitNullish(fields),
        },
      },
      responseValidator: z.object({
        data: recordValidator,
      }),
      customRetryHandler: createFieldValidationRetryHandler<RecordBody>({
        context: `updateRecord(objectId=${objectId}, recordId=${recordId})`,
        getFields: (body) => body.data.values,
        setFields: (body, fields) => ({ data: { values: fields } }),
        lookupApiSlug: (attributeId) => this.lookupApiSlugForAttribute({ objectId, attributeId }),
      }),
    });
    return response.data;
  }

  async deleteRecord({ objectId, recordId }: { objectId: string; recordId: string }) {
    await this.fetch({
      route: `/v2/objects/${objectId}/records/${recordId}`,
      method: 'DELETE',
    });
  }

  async createRecord({ objectId, fields }: { objectId: string; fields: Record<string, unknown> }) {
    const response = await this.fetch({
      route: `/v2/objects/${objectId}/records`,
      method: 'POST',
      body: {
        data: {
          values: omitNullish(fields),
        },
      },
      responseValidator: z.object({
        data: recordValidator,
      }),
      customRetryHandler: createFieldValidationRetryHandler<RecordBody>({
        context: `createRecord(objectId=${objectId})`,
        getFields: (body) => body.data.values,
        setFields: (body, fields) => ({ data: { values: fields } }),
        lookupApiSlug: (attributeId) => this.lookupApiSlugForAttribute({ objectId, attributeId }),
      }),
    });

    return response.data;
  }

  /**
   * Page through all records of an object type. Used by the translation-graph
   * snapshot driver to enumerate records for backfill.
   *
   * Attio's `POST /v2/objects/{objectId}/records/query` accepts `limit` and
   * `offset`; we ask for the max page size and let the caller iterate until
   * a short page is returned.
   */
  async queryRecordsPage({
    objectId,
    limit,
    offset,
  }: {
    objectId: string;
    limit: number;
    offset: number;
  }): Promise<AttioRecord[]> {
    const results = await this.fetch({
      route: `/v2/objects/${objectId}/records/query`,
      method: 'POST',
      body: { limit, offset },
      responseValidator: z.object({
        data: z.array(recordValidator),
      }),
    });
    return results.data;
  }

  /**
   * Filter-driven record query. `filter` is the raw Attio query-API filter
   * body (`{attr: {$eq: value}, ...}` for AND, `{$or: [...]}` for OR).
   * Used by the translation-graph adapter's `resolveEntity` to find an
   * existing record matching a uniqueness constraint set. Bounded `limit`
   * because callers consume one record (single-match resolution) or
   * detect ambiguity (>1 result → don't merge).
   */
  async queryRecordsWithFilter({
    objectId,
    filter,
    limit,
    offset,
  }: {
    objectId: string;
    filter: unknown;
    limit: number;
    /** Page offset — set when paginating a filtered snapshot (chunk 7). */
    offset?: number;
  }): Promise<AttioRecord[]> {
    const results = await this.fetch({
      route: `/v2/objects/${objectId}/records/query`,
      method: 'POST',
      body: { filter, limit, ...(offset !== undefined ? { offset } : {}) },
      responseValidator: z.object({
        data: z.array(recordValidator),
      }),
    });
    return results.data;
  }

  /**
   * Page through all entries of a list. Each entry carries the parent record
   * reference (`parent_record_id` + `parent_object`) so callers can fetch the
   * full record to feed downstream work.
   */
  async queryListEntriesPage({
    listId,
    limit,
    offset,
  }: {
    listId: string;
    limit: number;
    offset: number;
  }): Promise<{
    entryId: string;
    parentRecordId: string | null;
    parentObjectId: string | null;
    entryValues: Record<string, unknown>;
    createdAt: string | null;
  }[]> {
    const results = await this.fetch({
      route: `/v2/lists/${listId}/entries/query`,
      method: 'POST',
      body: { limit, offset },
      responseValidator: z.object({
        data: z.array(listEntryValidator),
      }),
    });
    return results.data.map((entry) => ({
      entryId: entry.id.entry_id,
      parentRecordId: entry.parent_record_id ?? null,
      parentObjectId: entry.parent_object ?? null,
      entryValues: entry.entry_values,
      createdAt: entry.created_at ?? null,
    }));
  }

  /**
   * Fetch the entries that belong to a record in a list. Each entry
   * carries its full `entry_values` so downstream traversal can read
   * the list-specific attributes (Stage, Owner, etc.). One page only
   * — the per-record entry count is small in practice and we prefer
   * a small bounded fetch over silent pagination.
   */
  async queryListEntriesForRecord({
    listId,
    recordId,
    limit = 50,
  }: {
    listId: string;
    recordId: string;
    limit?: number;
  }): Promise<{ entryId: string; parentRecordId: string; parentObject: string | null; entryValues: Record<string, unknown> }[]> {
    const response = await this.fetch({
      route: `/v2/lists/${listId}/entries/query`,
      method: 'POST',
      body: {
        filter: { parent_record_id: { '$eq': recordId } },
        limit,
      },
      responseValidator: z.object({
        data: z.array(listEntryValidator),
      }),
    });
    return response.data.map((entry) => ({
      entryId: entry.id.entry_id,
      parentRecordId: entry.parent_record_id ?? recordId,
      parentObject: entry.parent_object ?? null,
      entryValues: entry.entry_values,
    }));
  }

  /**
   * Create a new list entry attaching a record to a list. Used by the
   * TG adapter when an action of a per-list synthetic type fires as a
   * child of a record action — `parentRecordId` comes from the parent
   * action's externalId; `entryValues` from the action's mapped fields.
   */
  async createListEntry({
    listId,
    parentObjectId,
    parentRecordId,
    entryValues,
  }: {
    listId: string;
    parentObjectId: string;
    parentRecordId: string;
    entryValues: Record<string, unknown>;
  }): Promise<{ entryId: string }> {
    const response = await this.fetch({
      route: `/v2/lists/${listId}/entries`,
      method: 'POST',
      body: {
        data: {
          parent_object: parentObjectId,
          parent_record_id: parentRecordId,
          entry_values: omitNullish(entryValues),
        },
      },
      responseValidator: z.object({
        data: listEntryValidator,
      }),
    });
    return { entryId: response.data.id.entry_id };
  }

  /**
   * Probe whether a record is a member of a list. One small query against
   * the list's entries endpoint, filtered by parent_record_id; returns
   * true on first match. Used by the translation-graph adapter to resolve
   * the synthetic `__list_membership` edge when traversing record → lists.
   */
  async isRecordInList({
    listId,
    recordId,
  }: {
    listId: string;
    recordId: string;
  }): Promise<boolean> {
    try {
      const response = await this.fetch({
        route: `/v2/lists/${listId}/entries/query`,
        method: 'POST',
        body: {
          filter: { parent_record_id: { '$eq': recordId } },
          limit: 1,
        },
        responseValidator: z.object({
          data: z.array(z.unknown()),
        }),
      });
      return response.data.length > 0;
    } catch {
      return false;
    }
  }

  async listStatuses({
    objectId,
    listId,
    attributeId,
  }: {
    objectId?: string;
    listId?: string;
    attributeId: string;
  }) {
    const response = await this.fetch({
      route: `/v2/${objectId ? 'objects' : 'lists'}/${objectId || listId}/attributes/${attributeId}/statuses`,
      method: 'GET',
      responseValidator: z.object({
        data: z.array(statusValidator),
      }),
    });

    return response.data
      .filter((status) => !status.is_archived)
      .map((status) => ({ id: status.id.status_id, name: status.title }));
  }

  async addRecordToList({
    recordId,
    listId,
    objectId,
    fields,
  }: {
    recordId: string;
    listId: string;
    objectId: string;
    fields: Record<string, unknown>;
  }) {
    const response = await this.fetch({
      route: `/v2/lists/${listId}/entries`,
      method: 'POST',
      body: {
        data: {
          parent_record_id: recordId,
          parent_object: objectId,
          entry_values: omitNullish(fields),
        },
      },
      responseValidator: z.object({
        data: z.object({
          id: z.object({
            workspace_id: z.string(),
            list_id: z.string(),
            entry_id: z.string(),
          }),
        }),
      }),
      customRetryHandler: createFieldValidationRetryHandler<ListEntryBody>({
        context: `addRecordToList(listId=${listId}, recordId=${recordId})`,
        getFields: (body) => body.data.entry_values,
        setFields: (body, fields) => ({
          data: {
            ...body.data,
            entry_values: fields,
          },
        }),
        lookupApiSlug: (attributeId) => this.lookupApiSlugForAttribute({ listId, attributeId }),
      }),
    });

    return response.data.id.entry_id;
  }

  async updateListEntry({
    entryId,
    listId,
    fields,
  }: {
    entryId: string;
    listId: string;
    fields: Record<string, unknown>;
  }) {
    const response = await this.fetch({
      route: `/v2/lists/${listId}/entries/${entryId}`,
      method: 'PATCH',
      body: {
        data: {
          entry_values: omitNullish(fields),
        },
      },
      responseValidator: z.object({
        data: listEntryValidator,
      }),
      customRetryHandler: createFieldValidationRetryHandler<ListEntryBody>({
        context: `updateListEntry(listId=${listId}, entryId=${entryId})`,
        getFields: (body) => body.data.entry_values,
        setFields: (body, fields) => ({ data: { entry_values: fields } }),
        lookupApiSlug: (attributeId) => this.lookupApiSlugForAttribute({ listId, attributeId }),
      }),
    });

    return response.data;
  }

  async listWorkspaceMembers() {
    const response = await this.fetch({
      route: '/v2/workspace_members',
      method: 'GET',
      responseValidator: z.object({
        data: z.array(
          z.object({
            id: z.object({
              workspace_id: z.string(),
              workspace_member_id: z.string(),
            }),
            first_name: z.string(),
            last_name: z.string(),
            email_address: z.string(),
          }),
        ),
      }),
    });

    return response.data.map((member) => ({
      id: member.id.workspace_member_id,
      firstName: member.first_name,
      lastName: member.last_name,
      email: member.email_address,
    }));
  }

  async createNote({
    parentObject,
    parentRecordId,
    title,
    content,
    format,
  }: {
    parentObject: string;
    parentRecordId: string;
    title: string;
    content: string;
    format: 'markdown' | 'plaintext';
  }) {
    const response = await this.fetch({
      route: '/v2/notes',
      method: 'POST',
      body: {
        data: {
          parent_object: parentObject,
          parent_record_id: parentRecordId,
          title,
          content,
          format,
        },
      },
      responseValidator: z.object({
        data: noteValidator,
      }),
    });

    return response.data;
  }

  async createTask({
    content,
    assignees,
    linkedRecords,
    deadlineAt,
  }: {
    content: string;
    assignees: { workspaceMemberId: string }[];
    linkedRecords: { targetObject: string; targetRecordId: string }[];
    deadlineAt?: string | null;
  }) {
    const response = await this.fetch({
      route: '/v2/tasks',
      method: 'POST',
      body: {
        data: {
          content,
          format: 'plaintext',
          deadline_at: deadlineAt ?? null,
          is_completed: false,
          assignees: assignees.map((a) => ({
            referenced_actor_type: 'workspace-member',
            referenced_actor_id: a.workspaceMemberId,
          })),
          linked_records: linkedRecords.map((r) => ({
            target_object: r.targetObject,
            target_record_id: r.targetRecordId,
          })),
        },
      },
      responseValidator: z.object({
        data: z.object({
          id: z.object({
            workspace_id: z.string(),
            task_id: z.string(),
          }),
        }),
      }),
    });

    return response.data;
  }

  /**
   * POST /v2/comments. Attio requires an author (a workspace member) on every
   * comment. Target is EITHER an existing thread (`threadId` — a reply) or a
   * record (`record` — starts a new thread on it); exactly one must be given.
   */
  async createComment({
    content,
    authorWorkspaceMemberId,
    record,
    threadId,
  }: {
    content: string;
    authorWorkspaceMemberId: string;
    record?: { object: string; recordId: string };
    threadId?: string;
  }) {
    const response = await this.fetch({
      route: '/v2/comments',
      method: 'POST',
      body: {
        data: {
          format: 'plaintext',
          content,
          author: { type: 'workspace-member', id: authorWorkspaceMemberId },
          ...(threadId
            ? { thread_id: threadId }
            : record
              ? { record: { object: record.object, record_id: record.recordId } }
              : {}),
        },
      },
      responseValidator: z.object({
        data: fullCommentValidator,
      }),
    });

    return response.data;
  }

  // -- File management --

  /**
   * Every file name currently on a record, across all pages of `listFilesPage`.
   * Backs `uploadFile`'s conflict resolution — listing once tells us the exact
   * free `(N)` to use instead of re-uploading the file's bytes over and over
   * just to probe names.
   */
  private async listAllFileNames({
    objectSlug,
    recordId,
  }: {
    objectSlug: string;
    recordId: string;
  }): Promise<Set<string>> {
    const names = new Set<string>();
    let cursor: string | undefined;
    for (;;) {
      const { files, nextCursor } = await this.listFilesPage({ object: objectSlug, recordId, cursor });
      for (const f of files) {
        if (f.name) names.add(f.name);
      }
      if (!nextCursor) break;
      cursor = nextCursor;
    }
    return names;
  }

  /** `file.source` is opened again for each attempt: the kit's own retries, and the name conflict retry below, send all of it from the start. */
  async uploadFile({
    file,
    fileName,
    objectSlug,
    recordId,
  }: {
    file: AttioUploadFile;
    fileName: string;
    objectSlug: string;
    recordId: string;
  }) {
    const tooLarge = attioFileTooLarge({ fileName, length: file.length });
    if (tooLarge !== undefined) throw tooLarge;
    const upload = (name: string) => {
      return this.fetch({
        route: '/v2/files/upload',
        method: 'POST',
        multipart: multipartForm({
          fields: { object: objectSlug, record_id: recordId },
          files: [{ name: 'file', filename: name, contentType: file.contentType, length: file.length, source: file.source }],
        }),
        responseValidator: z.object({
          data: z.object({
            id: z.object({
              workspace_id: z.string(),
              file_id: z.string(),
            }),
            name: z.string(),
            content_type: z.string().nullable(),
            content_size: z.number().nullable(),
          }),
        }),
      });
    };

    // Attio scopes file names uniquely per record, so a re-run of an
    // already-uploaded movement (or two runs racing) collides on the exact
    // same name. Rather than probing suffixes blind, the FIRST conflict lists
    // the record's existing files and jumps straight to the lowest free `(N)`;
    // a conflict on that computed name (a concurrent upload winning the race)
    // just bumps past it and retries.
    let candidateName = fileName;
    let existingNames: Set<string> | null = null;
    let nextN = 1;

    for (let attempt = 1; ; attempt++) {
      try {
        const response = await upload(candidateName);
        return {
          fileId: response.data.id.file_id,
          name: response.data.name,
          contentType: response.data.content_type,
          contentSize: response.data.content_size,
        };
      } catch (e) {
        if (!(e instanceof Error) || !isUploadUniquenessConflict(e) || attempt >= MAX_UPLOAD_ATTEMPTS) {
          throw e;
        }

        if (existingNames) {
          nextN++;
        } else {
          existingNames = await this.listAllFileNames({ objectSlug, recordId });
          while (existingNames.has(suffixFileName(fileName, nextN))) nextN++;
        }
        candidateName = suffixFileName(fileName, nextN);
      }
    }
  }

  /**
   * Download a file's bytes by id. `GET /v2/files/{file_id}/download` answers
   * a 302 to a short-lived signed link on another host. A component's fetch
   * never follows a redirect, so the module does: a second request to the
   * link, which carries no Authorization (the token is Attio's, not the
   * link host's). The answer is the final response's body, never collected,
   * with the length it states.
   *
   * The signed link and the token are left out of every text a failure
   * carries; the link's host stays in it. The package declares
   * `lf.reachesAnyHost`, so the host program lets the second request go to the
   * link's host over https on port 443.
   */
  async downloadFile({
    fileId,
  }: {
    fileId: string;
  }): Promise<{ body: ReadableStream<Uint8Array>; size?: number; contentType: string | null }> {
    const route = `/v2/files/${fileId}/download`;
    const named = `GET ${route}`;
    let response: Response;
    try {
      response = await this.transportFetch(new URL(`${this.baseUrl}${route}`), {
        method: 'GET',
        headers: { Authorization: 'Bearer ' + this.accessToken },
        redirect: 'manual',
      });
    } catch (error) {
      if (isPolicyRefusal(error)) throw error;
      throw new Error(`Attio file download failed: ${named} — ${this.withoutSecrets(error instanceof Error ? error.message : String(error), [])}`);
    }
    if (response.status >= 300 && response.status < 400) {
      const location = response.headers.get('location');
      void response.body?.cancel().catch(() => undefined);
      if (location === null || location === '') throw new Error(`Attio file download failed: ${named} → ${response.status}, which names no link to follow`);
      const link = this.signedLinkOf({ location, named, status: response.status });
      response = await this.followSignedLink({ link, named });
    }
    if (response.status >= 400 || !response.body) {
      const text = await answerText(response);
      throw new Error(
        `Attio file download failed: ${named} → ${response.status} (${response.statusText})${text ? `: ${this.withoutSecrets(text, [])}` : ''}`,
      );
    }
    const stated = Number(response.headers.get('content-length'));
    return {
      body: response.body,
      ...(response.headers.has('content-length') && Number.isSafeInteger(stated) && stated >= 0 ? { size: stated } : {}),
      contentType: response.headers.get('content-type'),
    };
  }

  /** The `Location` as a link to follow: absolute, and https unless it is on the host name of the base URL the user gave (any port: a stand-in serves its links from another port), whose own scheme is then allowed. A refusal names the host and scheme, never the link's path or query. */
  private signedLinkOf({ location, named, status }: { location: string; named: string; status: number }): URL {
    const refuse = (why: string): Error => new Error(`Attio file download failed: ${named} → ${status}, ${why}`);
    let link: URL;
    try {
      link = new URL(location);
    } catch {
      try {
        new URL(location, this.baseUrl);
      } catch {
        throw refuse('whose link is not a web address');
      }
      throw refuse('whose link is relative; the module follows only an absolute https link');
    }
    const base = new URL(this.baseUrl);
    const onBase = link.hostname === base.hostname && link.protocol === base.protocol;
    if (link.protocol !== 'https:' && !onBase) throw refuse(`whose link on ${link.host} uses ${link.protocol.replace(/:$/, '')}; the module follows only https`);
    return link;
  }

  /** The one hop to the signed link: no Authorization, no further redirect, and nothing of the link in a failure's text. */
  private async followSignedLink({ link, named }: { link: URL; named: string }): Promise<Response> {
    const secrets = [link];
    const fail = (why: string): Error => new Error(`Attio file download failed: ${named} — the signed link on ${link.host} ${why}`);
    let response: Response;
    try {
      response = await this.transportFetch(link, { method: 'GET', redirect: 'manual' });
    } catch (error) {
      if (isPolicyRefusal(error)) throw error;
      if (error instanceof RetriesExhaustedError) throw fail(`answered ${this.withoutSecrets(error.message, secrets)}`);
      throw fail(`could not be fetched (${this.withoutSecrets(error instanceof Error ? error.message : String(error), secrets)})`);
    }
    if (response.status >= 300 && response.status < 400) {
      void response.body?.cancel().catch(() => undefined);
      throw fail(`answered ${response.status}, a redirect the module does not follow`);
    }
    if (response.status >= 400) {
      void response.body?.cancel().catch(() => undefined);
      throw fail(`answered ${response.status} (${response.statusText})`);
    }
    return response;
  }

  /** `text` without the token, and without the signed link: its address is written as its host alone, and its query is dropped wherever it stands. */
  private withoutSecrets(text: string, links: URL[]): string {
    let clean = this.accessToken === '' ? text : text.split(this.accessToken).join('[token]');
    for (const link of links) {
      clean = clean.split(link.href).join(`${link.origin}/[signed link]`);
      if (link.search.length > 1) clean = clean.split(link.search).join('?[signed link]');
    }
    return clean;
  }

  // -- Webhook management --

  async createWebhook(options: {
    targetUrl: string;
    subscriptions: { event_type: string; filter?: Record<string, unknown> | null }[];
  }) {
    const response = await this.fetch({
      route: '/v2/webhooks',
      method: 'POST',
      body: {
        data: {
          target_url: options.targetUrl,
          subscriptions: options.subscriptions,
        },
      },
      responseValidator: z.object({
        data: z.object({
          id: z.object({
            workspace_id: z.string(),
            webhook_id: z.string(),
          }),
          status: z.string(),
          secret: z.string(),
        }),
      }),
    });

    return {
      webhookId: response.data.id.webhook_id,
      workspaceId: response.data.id.workspace_id,
      secret: response.data.secret,
      status: response.data.status,
    };
  }

  /** PATCH /v2/webhooks/{webhook_id} — update an existing webhook's event
   *  subscriptions (and/or target URL) in place. The response carries the
   *  webhook object WITHOUT its secret (Attio only issues that at
   *  creation), so callers keep the stored one. */
  async updateWebhook(options: {
    webhookId: string;
    targetUrl?: string;
    subscriptions?: { event_type: string; filter?: Record<string, unknown> | null }[];
  }) {
    const response = await this.fetch({
      route: `/v2/webhooks/${options.webhookId}`,
      method: 'PATCH',
      body: {
        data: {
          ...(options.targetUrl !== undefined ? { target_url: options.targetUrl } : {}),
          ...(options.subscriptions !== undefined
            ? { subscriptions: options.subscriptions }
            : {}),
        },
      },
      responseValidator: z.object({
        data: z
          .object({
            id: z.object({ workspace_id: z.string(), webhook_id: z.string() }),
            status: z.string(),
          })
          .passthrough(),
      }),
    });
    return {
      webhookId: response.data.id.webhook_id,
      status: response.data.status,
    };
  }

  async deleteWebhook(webhookId: string) {
    await this.fetch({
      route: `/v2/webhooks/${webhookId}`,
      method: 'DELETE',
      body: undefined,
      responseValidator: z.object({}).passthrough(),
    });
  }
}

const clientsByAccessToken: Record<string, { client: AttioAPIClient; options: AttioClientOptions }> = {};

/** One client per token (and base URL), so the attributes it caches are shared; a caller that gives another fetch or upload gets a client of its own. */
const getAttioClient = (accessToken: string, baseUrl?: string, options: AttioClientOptions = {}): AttioAPIClient => {
  const cacheKey = baseUrl ? `${accessToken}:${baseUrl}` : accessToken;
  const held = clientsByAccessToken[cacheKey];
  if (held !== undefined && held.options.fetch === options.fetch) return held.client;
  const client = new AttioAPIClient({ accessToken, baseUrl }, options);
  clientsByAccessToken[cacheKey] = { client, options };
  return client;
};
export {
  AttioAPIClient,
  attioCredsParser,
  getAttioClient,
  attioAttributeTypeValidator,
  AttioRecord,
  AttioListEntry,
};
