import { z } from 'zod';
import { writeFailureUnder, type WireDeclaredLimitShape } from 'engine-contracts';
import { toBase64, utf8 } from 'module-kit/hashing';
import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
import { multipartForm, type MultipartFile, type MultipartForm } from 'module-kit/multipart';
import type { StreamingFetch } from 'module-kit/request_body';
import { declaredRequests, endedByHost, isLimitReached, retryingFetch, type RetryFetchOptions } from 'module-kit/retry_fetch';

import { logger } from 'movement-engine/public/log';
import { CallMemo } from './call_memo';
import { WriteLedger } from './landed_writes';
import { DEFAULT_HELD_SHAPES, DEFAULT_INTERACTION_PAGES, DEFAULT_PAGE_SIZE, DEFAULT_REFUSED_KEY_SECONDS, DEFAULT_SCHEMA_CACHE_SECONDS, DEFAULT_SEARCH_RECORDS } from './settings';
import packageJson from './package.json';

async function parseJsonResponse(response: Response, serviceName: string): Promise<unknown> {
  const text = await response.text();
  try {
    return JSON.parse(text);
  } catch {
    logger.error(`${serviceName} returned non-JSON response`, { status: response.status, body: text });
    throw new Error(`${serviceName} returned non-JSON response (${response.status}): ${text.slice(0, 200)}`);
  }
}

/** Affinity's limits, declared by the module (index.ts) and kept by the host
 *  for each request the client sends through the call's fetch: four in flight
 *  per credential. */
const AFFINITY_LIMITS: readonly WireDeclaredLimitShape[] = [{ scope: 'credential', concurrent: 4 }];

/** Affinity v1 pages every collection endpoint the same way: `page_size` is
 *  both defaulted and capped at 500, and `next_page_token` comes back exactly
 *  while more remain. Sent explicitly so the page size is a stated fact rather
 *  than a default we inherit. */

/** A search's query: the term (none for the whole workspace) and the page. */
function searchQuery(term: string, pageSize: number, pageToken: string | undefined): Record<string, string> {
  return {
    ...(term ? { term } : {}),
    page_size: String(pageSize),
    ...(pageToken !== undefined ? { page_token: pageToken } : {}),
  };
}

type SearchPage<T> = (pageSize: number, pageToken?: string) => Promise<{ records: T[]; next: string | null }>;

/** A search for a match that Affinity had more to answer when it reached the
 *  install's limit: a record that fits the rule may sit further on, so the
 *  write cannot tell whether it is there or whether a second one is. Nothing
 *  was written. */
class AffinitySearchCutShort extends WriteNotAppliedError {
  constructor({ term, read, limit }: { term: string; read: number; limit: number }) {
    super(
      `AffinityAdapter: the search of Affinity for "${term}" could not be read to its end: it stopped after ${read} records, ` +
        `the most the setting search_records allows (${limit}), so the write cannot rule out a record further on that fits. Nothing was written. ` +
        'Name a narrower `unique by` (the Domain of a company, the Email of a person), or raise the setting: ' +
        `listen-fire connect @lf/affinity --setting search_records=${limit * 2}.`,
    );
    this.name = 'AffinitySearchCutShort';
  }
}

/**
 * Every record Affinity answers a search for a match with, page by page at
 * the page size (500 by default) from the top until it says there are no more. Affinity does not
 * document how it orders a search, so a record that fits the rule (the
 * user's own company behind the global ones, or a second holder of a domain)
 * can sit on any page. The caller counts only the records that fit its rule
 * exactly; Affinity's substring hits are only read. Past `limit` records with
 * more to come, the write refuses by name.
 */
async function everyHit<T>(page: SearchPage<T>, { term, limit, pageSize }: { term: string; limit: number; pageSize: number }): Promise<T[]> {
  const all: T[] = [];
  const tokens = new PageTokens(`the search for "${term}"`);
  let token: string | undefined;
  for (;;) {
    const { records, next } = await page(pageSize, token);
    all.push(...records);
    if (!next) return all;
    if (all.length >= limit) throw new AffinitySearchCutShort({ term, read: all.length, limit });
    token = tokens.follow(next, all.length);
  }
}

/** Every record behind a first page, following Affinity's token page by page. */
async function everyPage<T>(what: string, page: (pageToken?: string) => Promise<{ records: T[]; next: string | null }>): Promise<T[]> {
  const all: T[] = [];
  const tokens = new PageTokens(what);
  let token: string | undefined;
  for (;;) {
    const { records, next } = await page(token);
    all.push(...records);
    if (!next) return all;
    token = tokens.follow(next, all.length);
  }
}

/** The page tokens one read has followed. A token Affinity gives a second time
 *  leads back to pages already read, and a page already read is answered from
 *  the call's memory without a request, so nothing else would ever stop it. */
class PageTokens {
  private readonly seen = new Set<string>();
  constructor(private readonly what: string) {}

  follow(token: string, read: number): string {
    if (this.seen.has(token)) {
      throw new Error(
        `AffinityAdapter: Affinity gave the same page token twice while reading ${this.what}, so the read would never end; it was stopped after ${read} records.`,
      );
    }
    this.seen.add(token);
    return token;
  }
}

/**
 * How long a workspace's own SHAPE is treated as settled: the field catalog,
 * the lists, and who the key belongs to.
 *
 * These change when a person edits their Affinity workspace, never when a run
 * writes — so asking again inside one run can only ever get the same answer
 * back. A single upsert asked for the field catalog seventeen times.
 *
 * Five minutes (`schema_cache_seconds`) is the window where both halves stay true: an author who adds a
 * field, then comes back to the editor, sees it; a run pays for it once. The
 * describe/authoring refresh and a re-connected credential drop it outright
 * (`invalidateSchemaCache`), so the TTL is the floor on staleness, not the
 * only way out of it.
 */

const MERGED_ENTITY_PATTERN = /(\w+_id): (\d+) no longer exists as it has been merged into (\d+)/;

class AffinityMergedEntityError extends Error {
  constructor(
    public readonly fieldName: string,
    public readonly oldId: string,
    public readonly newId: string,
  ) {
    super(`Affinity entity ${fieldName} ${oldId} has been merged into ${newId}`);
    this.name = 'AffinityMergedEntityError';
  }
}

/** Any refusal Affinity answers with, carrying the status and body so callers
 *  match on structure rather than on the message text. */
class AffinityRequestError extends Error {
  constructor(
    public readonly status: number,
    public readonly body: string | undefined,
    statusText: string,
  ) {
    super(`Affinity Error: ${status} (${statusText}): ${body}`);
    this.name = 'AffinityRequestError';
  }
}

/** Whether Affinity answered 404, by the response's status and nothing in its body. */
export const isAffinityNotFound = (error: unknown): boolean => error instanceof AffinityRequestError && error.status === 404;

/** A write Affinity refused with a 4xx: nothing was written, so sending it
 *  again does not apply it twice. It carries the status and body as `AffinityRequestError` does. */
class AffinityWriteRefusedError extends WriteNotAppliedError {
  constructor(
    status: number,
    public readonly body: string | undefined,
    statusText: string,
  ) {
    super(`Affinity Error: ${status} (${statusText}): ${body}`, { status });
    this.name = 'AffinityWriteRefusedError';
  }
}

/** Affinity refusing an organisation's domain as badly formatted. */
function isDomainRefusal(e: unknown): boolean {
  return (e instanceof AffinityRequestError || e instanceof AffinityWriteRefusedError) && e.status === 422 && (e.body ?? '').includes('Field domain');
}

/** The host stopped the request: its limits gave it no place in time, or the
 *  call is over (past its deadline or the run's request total). */
function isHostStop(e: unknown): boolean {
  return isLimitReached(e) || endedByHost(e);
}

/** The call cannot go on: the host stopped it, or Affinity refused the API key.
 *  Never read as "Affinity found nothing": the same request meets the same host
 *  and the same key again. */
function endsTheCall(e: unknown): boolean {
  return isHostStop(e) || e instanceof CredentialRefusedError;
}

const affinityCredsParser = z.object({
  apiKey: z.string(),
  baseUrl: z.string().url().optional(),
  /** The account-level "Webhook Signature Key" (profile's API tab). OPTIONAL
   *  extra security: when present, inbound webhook deliveries are HMAC-verified
   *  against it; absent, deliveries are trusted on URL secrecy. */
  webhookSignatureKey: z.string().optional(),
});

// Only validate fields we care about. Affinity doesn't list anything as
// optional or nullable, so let's assume most things might be.

// https://api-docs.affinity.co/#the-list-resource
const listValidator = z.object({
  id: z.number(),
  name: z.string().nullish(),
  // The list's entity kind — 0 person, 1 organization, 8 opportunity. Every
  // entry on the list is on exactly one entity of this kind, so it decides the
  // list-entry's single parent up-hop and its list-scoped custom-field type.
  type: z.number().nullish(),
});

const listEntryPayloadValidator = z.object({
  entity_id: z.number(),
});

const listEntryValidator = z.object({
  id: z.number(),
  list_id: z.number(),
  entity_id: z.number(),
  created_at: z.string(),
});

// https://api-docs.affinity.co/#the-organization-resource
const organisationValidator = z.object({
  id: z.number(),
  name: z.string().nullish(),
  domain: z.string().nullish(),
  domains: z.array(z.string()).nullish(),
  person_ids: z.array(z.number()).nullish(),
  global: z.boolean().nullish(),
  list_entries: z.array(listEntryValidator).nullish(),
});

const organisationPayloadValidator = z.object({
  name: z.string(),
  domain: z.string().nullish(),
  person_ids: z.array(z.number()).nullish(),
});

const organisationUpdatePayloadValidator = z.object({
  domain: z.string(),
});

const personValidator = z.object({
  id: z.number(),
  first_name: z.string().nullish(),
  last_name: z.string().nullish(),
  primary_email: z.string().nullish(),
  emails: z.array(z.string()).nullish(),
  organization_ids: z.array(z.number()).nullish(),
  list_entries: z.array(listEntryValidator).nullish(),
});

const personPayloadValidator = z.object({
  first_name: z.string(),
  last_name: z.string(),
  emails: z.array(z.string()),
  organization_ids: z.array(z.number()).optional(),
});

const personUpdatePayloadValidator = z.object({
  first_name: z.string().optional(),
  last_name: z.string().optional(),
  emails: z.array(z.string()).optional(),
  organization_ids: z.array(z.number()).optional(),
});

const fieldsValidator = z.object({
  id: z.number(),
  name: z.string(),
  list_id: z.number().nullable(),
  enrichment_source: z.string().nullable(),
  value_type: z.number(),
  allows_multiple: z.boolean(),
  track_changes: z.boolean(),
  dropdown_options: z
    .object({
      id: z.number(),
      text: z.string(),
      rank: z.number(),
      color: z.number(),
    })
    .array()
    .nullable(),
});

const locationFieldValue = z.object({
  street_address: z.string().nullable(),
  city: z.string().nullable(),
  state: z.string().nullable(),
  country: z.string().nullable(),
  continent: z.string().nullable(),
});

const valueType = {
  PERSON: 0,
  ORGANIZATION: 1,
  DROPDOWN: 2,
  NUMBER: 3,
  DATE: 4,
  LOCATION: 5,
  TEXT: 6,
  RANKED_DROPDOWN: 7,
} as const;

const rankedDropdownValidator = z.object({
  color: z.number().nullish(),
  id: z.number(),
  rank: z.number(),
  text: z.string(),
});

const fieldValuesValidator = z.intersection(
  z.object({
    id: z.number(),
    field_id: z.number(),
    list_entry_id: z.number().nullable(),
    entity_type: z.number(),
    entity_id: z.number(),
  }),
  z.union([
    z.object({
      value_type: z.literal(valueType.PERSON),
      value: z.union([z.number(), z.number().array(), z.null()]),
    }),
    z.object({
      value_type: z.literal(valueType.ORGANIZATION),
      value: z.union([z.number(), z.number().array(), z.null()]),
    }),
    z.object({
      value_type: z.literal(valueType.DROPDOWN),
      value: z.union([z.number(), z.number().array(), z.string(), z.string().array(), z.null()]),
    }),
    z.object({
      value_type: z.literal(valueType.NUMBER),
      value: z.union([z.number(), z.number().array(), z.null()]),
    }),
    z.object({
      value_type: z.literal(valueType.DATE),
      value: z.union([
        z.string().datetime({ offset: true }),
        z.string().datetime({ offset: true }).array(),
        z.null(),
      ]),
    }),
    z.object({
      value_type: z.literal(valueType.LOCATION),
      value: z.union([locationFieldValue, locationFieldValue.array(), z.null()]),
    }),
    z.object({
      value_type: z.literal(valueType.TEXT),
      value: z.union([z.string(), z.string().array(), z.null()]),
    }),
    z.object({
      value_type: z.literal(valueType.RANKED_DROPDOWN),
      value: z.union([rankedDropdownValidator, rankedDropdownValidator.array(), z.null()]),
    }),
  ]),
);

type FieldValue = z.infer<typeof fieldValuesValidator>;
type AffinityOrganisationRecord = z.infer<typeof organisationValidator>;
type OrganisationRefs = { id: number; person_ids?: number[] | null };
type PersonRefs = { id: number; organization_ids?: number[] | null };
type AffinityPersonSearchRecord = z.infer<typeof personValidator>;

/** The part of a written row that says whose answers it changed. Lenient: it
 *  steers what is forgotten, never whether the write succeeded. */
const fieldValueOwnerValidator = z
  .object({ entity_id: z.number().nullish(), list_entry_id: z.number().nullish() })
  .passthrough()
  .nullish()
  .catch(null);

const noteValidator = z.object({
  id: z.number(),
  content: z.string().nullish(),
  created_at: z.string(),
  updated_at: z.string().nullish(),
  creator_id: z.number().nullish(),
  type: z.number().nullish(),
  /** Reply threading: the note this note replies to (null = top-level). */
  parent_id: z.number().nullish(),
  person_ids: z.array(z.number()).nullish(),
  organization_ids: z.array(z.number()).nullish(),
  opportunity_ids: z.array(z.number()).nullish(),
});

// https://api-docs.affinity.co/#the-opportunity-resource
const opportunityValidator = z.object({
  id: z.number(),
  name: z.string().nullish(),
  person_ids: z.array(z.number()).nullish(),
  organization_ids: z.array(z.number()).nullish(),
  list_entries: z.array(listEntryValidator.passthrough()).nullish(),
});

// https://api-docs.affinity.co/#the-entity-file-resource
const entityFileValidator = z.object({
  id: z.number(),
  name: z.string().nullish(),
  size: z.number().nullish(),
  person_id: z.number().nullish(),
  organization_id: z.number().nullish(),
  opportunity_id: z.number().nullish(),
  uploader_id: z.number().nullish(),
  created_at: z.string().nullish(),
});

/** Embedded person objects on reminders / interactions (creator, owner,
 *  attendee `persons`, email `from`/`to`/`cc`). */
const embeddedPersonValidator = z
  .object({
    id: z.number(),
    first_name: z.string().nullish(),
    last_name: z.string().nullish(),
    primary_email: z.string().nullish(),
    emails: z.array(z.string()).nullish(),
  })
  .passthrough();

// https://api-docs.affinity.co/#the-reminder-resource
const reminderValidator = z
  .object({
    id: z.number(),
    type: z.number(),
    reset_type: z.number().nullish(),
    status: z.number(),
    content: z.string().nullish(),
    due_date: z.string().nullish(),
    created_at: z.string().nullish(),
    completed_at: z.string().nullish(),
    reminder_days: z.number().nullish(),
    creator: embeddedPersonValidator.nullish(),
    owner: embeddedPersonValidator.nullish(),
    completer: embeddedPersonValidator.nullish(),
    person: embeddedPersonValidator.nullish(),
    organization: z.object({ id: z.number() }).passthrough().nullish(),
    opportunity: z.object({ id: z.number() }).passthrough().nullish(),
  })
  .passthrough();

// https://api-docs.affinity.co/#the-relationship-strength-resource
const relationshipStrengthValidator = z.object({
  internal_id: z.number(),
  external_id: z.number(),
  strength: z.number(),
});

/** Affinity interaction type codes (https://api-docs.affinity.co/#interactions-types). */
const INTERACTION_TYPE = {
  MEETING: 0,
  CALL: 1,
  CHAT_MESSAGE: 2,
  EMAIL: 3,
} as const;

type InteractionType = (typeof INTERACTION_TYPE)[keyof typeof INTERACTION_TYPE];

// The interaction resource's shape varies by type (meeting/call carry
// attendees + start/end; chat carries direction; email carries
// subject/from/to/cc) — validate the common core and pass the rest through.
const interactionValidator = z
  .object({
    id: z.number(),
    date: z.string().nullish(),
    type: z.number(),
    title: z.string().nullish(),
    subject: z.string().nullish(),
    direction: z.number().nullish(),
    start_time: z.string().nullish(),
    end_time: z.string().nullish(),
    attendees: z.array(z.string()).nullish(),
    notes: z.array(z.number()).nullish(),
    persons: z.array(embeddedPersonValidator).nullish(),
    from: embeddedPersonValidator.nullish(),
    to: z.array(embeddedPersonValidator).nullish(),
    cc: z.array(embeddedPersonValidator).nullish(),
  })
  .passthrough();

type AffinityInteraction = z.infer<typeof interactionValidator>;

const webhookSubscriptionValidator = z
  .object({
    id: z.number(),
    webhook_url: z.string(),
    subscriptions: z.array(z.string()),
  })
  .passthrough();

/** The workspace's shape as one credential reaches it, kept across the
 *  clients made for that credential (`getAffinityClient`). The PROMISE is
 *  stored, not the payload, so callers that ask at the same moment share one
 *  request instead of racing into several. */
/** `ttl` is how long an entry answers; absent, the shape's own five minutes. */
type WorkspaceShape = Map<string, { at: number; value: Promise<unknown>; owner: object; ttl?: number }>;

interface AffinityClientOptions {
  apiKey: string;
  baseUrl?: string;
  /** What every request goes through: the call's `ctx.fetch`. */
  fetch: StreamingFetch;
  /** The shape cache of this credential's workspace; a fresh one when absent. */
  shape?: WorkspaceShape;
  retry?: RetryFetchOptions;
  /** The most records one search for a match reads (`search_records`). Asked as each search starts, so a bad setting fails the write that searches, naming the setting. */
  searchRecords?: () => number;
  /** The most pages one request for interactions follows (`interaction_pages`); asked as each read starts. */
  interactionPages?: () => number;
  /** How long a schema read answers (`schema_cache_seconds`), how long a refused key does (`refused_key_seconds`) and the records one request of a search or list asks for (`page_size`); asked as each is used. */
  schemaCacheSeconds?: () => number;
  refusedKeySeconds?: () => number;
  pageSize?: () => number;
}

class AffinityAPIClient {
  private apiKey: string;
  private baseUrl: string;

  /**
   * The workspace's shape, kept by credential: what it caches belongs to
   * exactly one Affinity workspace. The layer above used to key the same cache
   * by TEAM, which handed a team's second Affinity connection the first
   * workspace's schema.
   */
  private readonly schemaCache: WorkspaceShape;

  /** What this client has read; a client lives for one call (call_memo.ts). */
  private readonly memo = new CallMemo();

  /** The write in progress, while one runs (`asOneWrite`). */
  private ledger: WriteLedger | undefined;

  // Transient failures (429, 5xx, network) are sent again here, by the module
  // kit's rule: a read always, a write only when Affinity refused it with a 429
  // or it never reached Affinity. A write that may have reached Affinity fails
  // with `WriteMayHaveAppliedError`. Through the call's fetch, each request
  // and each retry asks the host's limits (`hostLimits`).
  private readonly send: StreamingFetch;

  private readonly searchRecords: () => number;

  private readonly interactionPages: () => number;

  private readonly schemaCacheSeconds: () => number;

  private readonly refusedKeySeconds: () => number;

  private readonly pageSize: () => number;

  constructor({ apiKey, baseUrl = 'https://api.affinity.co', fetch, shape, retry, searchRecords, interactionPages, schemaCacheSeconds, refusedKeySeconds, pageSize }: AffinityClientOptions) {
    this.searchRecords = searchRecords ?? (() => DEFAULT_SEARCH_RECORDS);
    this.interactionPages = interactionPages ?? (() => DEFAULT_INTERACTION_PAGES);
    this.schemaCacheSeconds = schemaCacheSeconds ?? (() => DEFAULT_SCHEMA_CACHE_SECONDS);
    this.refusedKeySeconds = refusedKeySeconds ?? (() => DEFAULT_REFUSED_KEY_SECONDS);
    this.pageSize = pageSize ?? (() => DEFAULT_PAGE_SIZE);
    this.apiKey = apiKey;
    this.baseUrl = baseUrl;
    this.schemaCache = shape ?? new Map();
    this.send = retryingFetch(fetch, { ...retry, declared: retry?.declared ?? declaredRequests(packageJson) });
  }

  // ── The call's read memo ──
  // A record read once in a call is read again by the write that follows it,
  // and again by the second write to the same record. The keys below name the
  // QUESTION; the writes further down forget the ones they just answered
  // differently.

  private recordKey(kind: 'person' | 'organization', id: number | string): string {
    return `record/${kind}/${id}`;
  }

  private listEntryKey(listId: number | string, listEntryId: number | string): string {
    return `record/list-entry/${listId}/${listEntryId}`;
  }

  private fieldValuesKey(kind: 'person' | 'organization' | 'list-entry', id: number): string {
    return `field-values/${kind}/${id}`;
  }

  private searchKey(kind: 'person' | 'organization', page: [term: string, pageSize: number, pageToken: string | null]): string {
    return `search/${kind}/${JSON.stringify(page)}`;
  }

  /**
   * Which of this call's remembered answers carry which record — `person:5` to
   * the key of every record read and search page that includes person 5,
   * either as itself or in an organization's `person_ids`. An employer is one
   * fact held on both sides (the person's `organization_ids`, the
   * organization's `person_ids`), so a person joining a company makes wrong
   * exactly the answers that carry either of them, and nothing else.
   *
   * Held in the call's own memo, so it lives and dies with the call.
   */
  private answersIndex(): Promise<Map<string, Set<string>>> {
    return this.memo.read(`index/answers`, async () => new Map<string, Set<string>>());
  }

  private async noteAnswer(key: string, carried: { organizations?: OrganisationRefs[]; persons?: PersonRefs[] }): Promise<void> {
    const index = await this.answersIndex();
    const refs = [
      ...(carried.organizations ?? []).flatMap((org) => [`organization:${org.id}`, ...(org.person_ids ?? []).map((id) => `person:${id}`)]),
      ...(carried.persons ?? []).flatMap((person) => [`person:${person.id}`, ...(person.organization_ids ?? []).map((id) => `organization:${id}`)]),
    ];
    for (const ref of refs) {
      const keys = index.get(ref) ?? new Set<string>();
      keys.add(key);
      index.set(ref, keys);
    }
  }

  /** Forget every remembered answer that carries one of these records. */
  private async forgetAnswersCarrying(refs: string[]): Promise<void> {
    const index = await this.answersIndex();
    this.memo.forget(...refs.flatMap((ref) => [...(index.get(ref) ?? [])]));
  }

  /** File a record we were handed (a write's own answer), and note what it carries. */
  private async fileRecord(kind: 'organization', record: OrganisationRefs): Promise<void>;
  private async fileRecord(kind: 'person', record: PersonRefs): Promise<void>;
  private async fileRecord(kind: 'organization' | 'person', record: OrganisationRefs | PersonRefs): Promise<void> {
    const key = this.recordKey(kind, record.id);
    this.memo.fill(key, record);
    await this.noteAnswer(key, kind === 'organization' ? { organizations: [record] } : { persons: [record] });
  }

  /** An entity read carries its list memberships inline, and each one IS the
   *  entry `getListEntry` would fetch. The deal that matched an organization
   *  then links owners onto its entry; that read is already answered. */
  private withMembershipsFiled<R extends { list_entries?: z.infer<typeof listEntryValidator>[] | null }>(record: R): R {
    for (const entry of record.list_entries ?? []) {
      this.memo.fill(this.listEntryKey(entry.list_id, entry.id), entry);
    }
    return record;
  }

  /** Every field-value answer for this workspace — for a write that cannot say
   *  which record it touched (a delete answers only `success`), or one that
   *  takes a whole record with it. */
  private forgetFieldValues(): void {
    this.memo.forgetUnder(`field-values/`);
  }

  /**
   * The answers a value row is part of, and no others: the record it sits on
   * (whose query also returns the rows on that record's list entries) and,
   * when it is list-scoped, its entry. A deal that fills one field on its entry
   * otherwise re-reads its owners, its founder and every other record the call
   * has already read — once per write, for the rest of the call.
   *
   * The row says which KIND of record `entity_id` is only through its field, so
   * both kinds go; the wrong one was never read.
   */
  private forgetFieldValuesOf(row: { entity_id?: number | null; list_entry_id?: number | null } | null): void {
    if (row?.entity_id == null) {
      this.forgetFieldValues();
      return;
    }
    this.memo.forget(
      this.fieldValuesKey('organization', row.entity_id),
      this.fieldValuesKey('person', row.entity_id),
      ...(row.list_entry_id != null ? [this.fieldValuesKey('list-entry', row.list_entry_id)] : []),
    );
  }

  /** A record that did not exist a moment ago is exactly what a search was
   *  asked about. Every search of that kind goes: a search answers with a
   *  MATCH, and only the workspace knows which terms the new record matches. */
  private forgetSearches(kind: 'person' | 'organization'): void {
    this.memo.forgetUnder(`search/${kind}`);
  }

  /** What each schema read of this call failed with: the catalog reads the lists
   *  and fields from several places, and a server that is down answers each of
   *  them its own retries' worth. The next call asks again. */
  private readonly failedSchemaReads = new Map<string, unknown>();

  /** A key Affinity refused stays refused: the next calls on it, which the host
   *  makes at once when it reads the schema, are answered with the refusal
   *  instead of each sending it again. */
  private keepRefusal(key: string, refusal: CredentialRefusedError): void {
    const kept = Promise.reject(refusal);
    kept.catch(() => undefined);
    this.schemaCache.set(key, { at: Date.now(), value: kept, owner: this, ttl: this.refusedKeySeconds() * 1000 });
  }

  private cachedSchema<T>(key: string, load: () => Promise<T>): Promise<T> {
    if (this.failedSchemaReads.has(key)) return Promise.reject(this.failedSchemaReads.get(key));
    const hit = this.schemaCache.get(key);
    if (hit && Date.now() - hit.at < (hit.ttl ?? DEFAULT_SCHEMA_CACHE_SECONDS * 1000)) {
      const shared = hit.value as Promise<T>;
      if (hit.owner === this) return shared;
      // The load was started under another call's fetch: the host ending THAT
      // call says nothing about this one, so this call asks again under its own.
      return shared.catch((err: unknown) => {
        if (!isHostStop(err)) throw err;
        return this.cachedSchema(key, load);
      });
    }
    // A FAILED load is not an answer — remembering it would serve the error to
    // everyone for the rest of the TTL, and the retry that would have fixed it
    // never happens.
    let value: Promise<T>;
    value = load().catch((err) => {
      if (this.schemaCache.get(key)?.value === value) this.schemaCache.delete(key);
      // A host stop ends THIS call and says nothing about the read: the stop is rethrown, never kept as the read's answer.
      if (!isHostStop(err)) this.failedSchemaReads.set(key, err);
      if (err instanceof CredentialRefusedError) this.keepRefusal(key, err);
      throw err;
    });
    this.schemaCache.set(key, { at: Date.now(), value, owner: this, ttl: this.schemaCacheSeconds() * 1000 });
    return value;
  }

  /** Forget the field catalog alone: a write met a value its cached catalog
   *  does not know (an option added in Affinity since it was read). */
  forgetFields(): void {
    const isFields = (key: string) => String(key).startsWith('fields:');
    for (const key of [...this.schemaCache.keys()]) if (isFields(key)) this.schemaCache.delete(key);
    for (const key of [...this.failedSchemaReads.keys()]) if (isFields(key)) this.failedSchemaReads.delete(key);
  }

  /** Forget the workspace's shape. Called where a person has just had reason to
   *  change it — the authoring refresh behind `describeConnection`, and a
   *  credential being (re)connected. */
  invalidateSchemaCache(): void {
    this.schemaCache.clear();
    this.failedSchemaReads.clear();
  }

  /**
   * Run one write: a failure after any of its data-changing requests landed
   * is one that may have been applied, and says what landed (landed_writes.ts).
   * A write inside a write (the fields of a record being created) is part of
   * the outer one, which decides.
   */
  async asOneWrite<T>(run: () => Promise<T>): Promise<T> {
    if (this.ledger) return run();
    const ledger = new WriteLedger();
    this.ledger = ledger;
    try {
      return await run();
    } catch (err) {
      throw ledger.failure(err);
    } finally {
      this.ledger = undefined;
    }
  }

  async fetch<T = unknown, U = unknown>({
    route,
    method,
    body,
    multipart,
    query,
    responseValidator,
  }: {
    route: string;
    method: string;
    body?: U;
    multipart?: MultipartForm;
    query?: Record<string, string>;
    responseValidator?: z.ZodType<T>;
    payloadValidator?: z.ZodType<U>;
  }): Promise<T> {
    const url = new URL(this.baseUrl + route);
    if (query) {
      Object.entries(query).forEach(([key, value]) => url.searchParams.append(key, value));
    }
    const headers: Record<string, string> = {
      Authorization: 'Basic ' + toBase64(utf8(':' + this.apiKey)),
    };
    if (body) {
      headers['Content-Type'] = 'application/json';
    }
    if (multipart) Object.assign(headers, multipart.headers);

    // The route alone: a search's query carries the name or email searched for.
    logger.info(`${method} ${route}`);
    const write = method !== 'GET';
    if (write && this.ledger) this.ledger.sent += 1;

    const response = await this.send(url, {
      method,
      headers,
      body: body ? JSON.stringify(body) : multipart?.body,
    });

    if (response.status >= 400) {
      let text;
      try {
        text = await response.text();
      } catch {
        // ignore
      }

      if (response.status === 422 && text) {
        const mergeMatch = text.match(MERGED_ENTITY_PATTERN);
        if (mergeMatch) {
          throw new AffinityMergedEntityError(mergeMatch[1], mergeMatch[2], mergeMatch[3]);
        }
      }

      // The host asks the credential's owner to reconnect; nothing was applied.
      if (response.status === 401) throw new CredentialRefusedError(`Affinity Error: 401 (${response.statusText}): ${text}. Affinity refused the API key: reconnect the @lf/affinity credential.`);
      if (!write) throw new AffinityRequestError(response.status, text, response.statusText);
      // A 408 or a server error says nothing about whether the write landed. The kit
      // ends 500, 502, 503 and 504 itself before this point; 408 and 501 are what reach it.
      if (response.status === 408 || response.status >= 500) {
        throw new WriteMayHaveAppliedError(`Affinity Error: ${response.status} (${response.statusText}): ${text}`, { status: response.status });
      }
      throw new AffinityWriteRefusedError(response.status, text, response.statusText);
    }

    const onRecord: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'entity_id') : undefined;
    const landed: { request: string; id?: number } | undefined = write
      ? { request: `${method} ${route}${typeof onRecord === 'number' ? ` on record ${onRecord}` : ''}` }
      : undefined;
    if (landed) this.ledger?.landed.push(landed);

    if (responseValidator) {
      try {
        const json = await parseJsonResponse(response, 'Affinity');
        try {
          const answer = responseValidator.parse(json);
          const id: unknown = typeof answer === 'object' && answer !== null ? Reflect.get(answer, 'id') : undefined;
          if (landed && typeof id === 'number') landed.id = id;
          return answer;
        } catch (e) {
          logger.error(`Affinity answered ${method} ${route} in a shape the module does not read`);
          throw e;
        }
      } catch (e) {
        // Affinity took the write and its answer cannot be read, so sending it again could apply it twice.
        if (write) throw new WriteMayHaveAppliedError(`${method} ${route}: the answer could not be read (${e instanceof Error ? e.message : String(e)}); the write may have been applied`, { cause: e });
        throw e;
      }
    }

    return null as T;
  }

  /**
   * Walk EVERY page of a v1 collection endpoint, concatenating as it goes.
   *
   * A root read means "all of them". Taking the first page and stopping is a
   * silent truncation at 500 — the answer is wrong only on workspaces big
   * enough to have a 501st record, which is exactly where it matters and
   * exactly where nobody is watching. Filters that thin the result (Affinity's
   * global dataset, say) belong AFTER this walk, never per page: a page whose
   * every record is dropped is still a page with a token behind it.
   */
  private async fetchAllPages<P extends { next_page_token?: string | null }, T>({
    route,
    query,
    pageValidator,
    select,
  }: {
    route: string;
    query?: Record<string, string>;
    pageValidator: z.ZodType<P>;
    select: (page: P) => T[];
  }): Promise<T[]> {
    const all: T[] = [];
    const tokens = new PageTokens(route);
    let pageToken: string | undefined;
    for (;;) {
      const page = await this.fetch({
        route,
        method: 'GET',
        query: {
          ...query,
          page_size: String(this.pageSize()),
          ...(pageToken !== undefined ? { page_token: pageToken } : {}),
        },
        responseValidator: pageValidator,
      });
      all.push(...select(page));
      const next = page.next_page_token;
      if (!next) return all;
      pageToken = tokens.follow(next, all.length);
    }
  }

  /**
   * One page of Affinity's answer to an organization search, in its own order,
   * remembered for the call by TERM — so the matcher's domain search and a read
   * narrowed by the same domain are one request, whichever comes first. No
   * term is the workspace itself, which pages the same way.
   */
  private organisationSearchPage(term: string, pageSize: number, pageToken?: string) {
    const key = this.searchKey('organization', [term, pageSize, pageToken ?? null]);
    return this.memo.read(key, () =>
      this.fetch({
        route: '/organizations',
        method: 'GET',
        query: searchQuery(term, pageSize, pageToken),
        responseValidator: z.object({
          organizations: organisationValidator.array(),
          next_page_token: z.string().nullish(),
        }),
      }).then(async (page) => {
        await this.noteAnswer(key, { organizations: page.organizations });
        return { records: page.organizations, next: page.next_page_token ?? null };
      }),
    );
  }

  /** Every organisation a search for a match finds (`everyHit`): its name or
   *  domain holds the term. The caller decides which fit its rule. */
  async findManyOrganisations({ search, includeGlobal }: { search: string; includeGlobal: boolean }) {
    const records = await everyHit((size, token) => this.organisationSearchPage(search, size, token), { term: search, limit: this.searchRecords(), pageSize: this.pageSize() });

    // The GLOBAL filter is ours, applied to the same answer — so both callers
    // share one search rather than each paying for the term.
    // Only include entries from the user's private CRM, not Affinity's full records
    return includeGlobal ? records : records.filter((org) => !org.global);
  }

  /**
   * Enumerate the instance's organizations — the TG root-collection read
   * (`crm-[o:Organization]-> …`). GET /organizations without a `term` returns
   * the workspace's own records; every page of them. Affinity's global dataset
   * is filtered out — a root read means "my CRM", not Affinity's entire
   * universe.
   *
   * `term` is the SAME read, narrowed: Affinity substring-matches it against
   * name and domain, so it can only ever return a superset of an equality on
   * either. That is what makes it safe to push a WHERE down to — the caller
   * still filters what comes back.
   */
  async listOrganisations({ term }: { term?: string } = {}) {
    const orgs = await everyPage(term ? `the organizations that hold "${term}"` : 'the organizations', (token) => this.organisationSearchPage(term ?? '', this.pageSize(), token));
    return orgs.filter((org) => !org.global);
  }

  /** Who this key belongs to. Read for ONE thing — the `<subdomain>.affinity.co`
   *  prefix under which every record's url is built — and the answer is a
   *  property of the key, so it is asked once per credential. */
  async getWhoami() {
    return this.cachedSchema('whoami', () =>
      this.fetch({
        route: '/auth/whoami',
        method: 'GET',
        responseValidator: whoamiValidator,
      }),
    );
  }

  async getOrganisationById(id: number) {
    const key = this.recordKey('organization', id);
    return this.memo.read(key, async () => {
      const org = this.withMembershipsFiled(
        await this.fetch({
          route: `/organizations/${id}`,
          method: 'GET',
          responseValidator: organisationValidator,
        }),
      );
      await this.noteAnswer(key, { organizations: [org] });
      return org;
    });
  }

  async createOrganisation({ name, domain }: { name: string; domain?: string | null }) {
    const org = await this.fetch({
      route: '/organizations',
      method: 'POST',
      body: {
        name,
        domain,
      },
      responseValidator: organisationValidator,
      payloadValidator: organisationPayloadValidator,
    });

    // A company that did not exist a moment ago is precisely what the searches
    // in this call were asked about, and one of them has already answered "no".
    this.forgetSearches('organization');
    await this.fileRecord('organization', org);

    // The confirming read, which the line above just made free.
    await this.getOrganisationById(org.id);

    return org;
  }

  // ── Deletes (2026-07-05) — Affinity v1 supports first-class deletes; each
  // returns { success: true } on the happy path. ──────────────────────────

  async deleteOrganisation(id: number) {
    const result = await this.fetch({ route: `/organizations/${id}`, method: 'DELETE' });
    this.memo.forget(this.recordKey('organization', id));
    this.forgetSearches('organization');
    this.forgetFieldValues();
    return result;
  }

  async deletePerson(id: number) {
    const result = await this.fetch({ route: `/persons/${id}`, method: 'DELETE' });
    this.memo.forget(this.recordKey('person', id));
    this.forgetSearches('person');
    this.forgetFieldValues();
    return result;
  }

  async deleteListEntry({ listId, listEntryId }: { listId: number; listEntryId: number }) {
    const result = await this.fetch({
      route: `/lists/${listId}/list-entries/${listEntryId}`,
      method: 'DELETE',
    });
    // The entry is gone, and so is the membership row every entity read carries
    // inline — which entity, only the entry knew.
    this.memo.forget(this.listEntryKey(listId, listEntryId));
    this.memo.forgetUnder(`record/`);
    this.forgetFieldValues();
    return result;
  }

  async deleteNote(id: number) {
    return this.fetch({ route: `/notes/${id}`, method: 'DELETE' });
  }

  async updateOrganisation({ id, domain }: { id: number; domain: string }) {
    const org = await this.fetch({
      route: `/organizations/${id}`,
      method: 'PUT',
      body: {
        domain,
      },
      responseValidator: organisationValidator,
      payloadValidator: organisationUpdatePayloadValidator,
    });

    // The response IS the record as it now stands; a domain change also
    // changes what a domain search answers.
    await this.fileRecord('organization', org);
    this.forgetSearches('organization');

    return org;
  }

  /** One page of a person search, remembered by term exactly as the
   *  organization search is: the matcher's email search and a read narrowed by
   *  that email are one request. */
  private personSearchPage(term: string, pageSize: number, pageToken?: string) {
    const key = this.searchKey('person', [term, pageSize, pageToken ?? null]);
    return this.memo.read(key, () =>
      this.fetch({
        route: '/persons',
        method: 'GET',
        query: searchQuery(term, pageSize, pageToken),
        responseValidator: z.object({
          persons: personValidator.array(),
          next_page_token: z.string().nullish(),
        }),
      }).then(async (page) => {
        await this.noteAnswer(key, { persons: page.persons });
        return { records: page.persons, next: page.next_page_token ?? null };
      }),
    );
  }

  /** Every person a search for a match finds (`everyHit`): a name or an email holds the term. */
  async findManyPeople({ search }: { search: string }) {
    return everyHit((size, token) => this.personSearchPage(search, size, token), { term: search, limit: this.searchRecords(), pageSize: this.pageSize() });
  }


  /** Enumerate the instance's persons — the TG root-collection read
   *  (`crm-[p:Person]-> …`), every page of it. `term` narrows it the same way
   *  the org list's does: a substring match over name and email, so a superset
   *  of any equality on either. */
  async listPersons({ term }: { term?: string } = {}) {
    return everyPage(term ? `the persons that hold "${term}"` : 'the persons', (token) => this.personSearchPage(term ?? '', this.pageSize(), token));
  }

  async getPersonById(id: number) {
    const key = this.recordKey('person', id);
    return this.memo.read(key, async () => {
      const person = this.withMembershipsFiled(
        await this.fetch({
          route: `/persons/${id}`,
          method: 'GET',
          responseValidator: personValidator,
        }),
      );
      await this.noteAnswer(key, { persons: [person] });
      return person;
    });
  }

  async createPerson({
    firstName,
    lastName,
    email,
    orgId,
  }: {
    firstName: string;
    lastName: string;
    email?: string | null;
    orgId?: number;
  }) {
    const person = await this.fetch({
      route: '/persons',
      method: 'POST',
      body: {
        first_name: firstName,
        last_name: lastName,
        emails: email ? [email] : [],
        organization_ids: orgId ? [orgId] : [],
      },
      responseValidator: personValidator,
      payloadValidator: personPayloadValidator,
    });

    // Nobody knows which terms a new person matches but Affinity, so every
    // person search goes. A person created INTO a company also changes that
    // company's people.
    this.forgetSearches('person');
    if (orgId) await this.forgetAnswersCarrying([`organization:${orgId}`]);
    await this.fileRecord('person', person);

    // The confirming read, which the line above just made free.
    await this.getPersonById(person.id);

    return person;
  }

  async updatePerson(id: number, payload: z.infer<typeof personUpdatePayloadValidator>) {
    const person = await this.fetch({
      route: `/persons/${id}`,
      method: 'PUT',
      body: payload,
      responseValidator: personValidator,
      payloadValidator: personUpdatePayloadValidator,
    });
    // Every answer that carries this person, or a company they now work for,
    // is wrong: the person's own record and searches that returned them, and
    // each organization's record and searches whose `person_ids` lists them or
    // should. Only an address or a name changes WHICH searches find a person,
    // so only then does every person search go.
    await this.forgetAnswersCarrying([
      `person:${id}`,
      ...(payload.organization_ids ?? []).map((orgId) => `organization:${orgId}`),
    ]);
    if (Object.keys(payload).some((field) => field !== 'organization_ids')) this.forgetSearches('person');
    // The response IS the record as it now stands.
    await this.fileRecord('person', person);
    return person;
  }

  async addPersonToOrganisation({
    person,
    org,
  }: {
    person: { id: number; organization_ids?: number[] | null };
    org: { id: number };
  }) {
    await this.updatePerson(person.id, {
      organization_ids: [...new Set([...(person.organization_ids ?? []), org.id])],
    });

    return null;
  }

  async getListById(id: number | string) {
    return this.fetch({
      route: `/lists/${id}`,
      method: 'GET',
      responseValidator: listValidator,
    });
  }

  async getAllLists() {
    const lists = await this.cachedSchema('lists', () =>
      this.fetch({
        route: '/lists',
        method: 'GET',
        responseValidator: listValidator.array(),
      }),
    );
    // A copy: the cached array outlives this call, and a caller that sorted or
    // spliced it would be editing every later caller's answer.
    return [...lists];
  }

  /**
   * Enumerate one list's entries — the TG root-collection read for a
   * per-list entry type (`crm-[e:\`List Entry — Pipeline\`]-> …`).
   * GET /lists/{list_id}/list-entries. `passthrough()` keeps the fields the
   * base validator doesn't name (notably `entity_type`, which the list-entry
   * parent traversal routes on).
   */
  async getListEntries({ listId }: { listId: number }) {
    return this.fetch({
      route: `/lists/${listId}/list-entries`,
      method: 'GET',
      responseValidator: listEntryValidator.passthrough().array(),
    });
  }

  async createListEntry({ list, org }: { list: { id: number }; org: { id: number } }) {
    const listEntry = await this.fetch({
      route: `/lists/${list.id}/list-entries`,
      method: 'POST',
      body: {
        entity_id: org.id,
      },
      payloadValidator: listEntryPayloadValidator,
      responseValidator: listEntryValidator,
    });

    // A membership is carried INLINE on the entity, so the entity we read
    // before this now says something untrue. Which kind of entity it is, this
    // call does not know — both go.
    this.memo.forget(
      this.recordKey('organization', org.id),
      this.recordKey('person', org.id),
    );
    this.memo.fill(this.listEntryKey(list.id, listEntry.id), listEntry);

    // The confirming read, which the line above just made free.
    const fetchedListEntry = await this.getListEntry({
      listId: list.id,
      listEntryId: listEntry.id,
    });

    return fetchedListEntry.id;
  }

  /**
   * One entry by id. Its `entity_id` is the organization or person the entry
   * stands for, which is what a list-scoped field value has to be posted
   * against — the entry alone is not an addressable owner of a value.
   */
  async getListEntry({ listId, listEntryId }: { listId: number; listEntryId: number }) {
    return this.memo.read(this.listEntryKey(listId, listEntryId), () =>
      this.fetch({
        route: `/lists/${listId}/list-entries/${listEntryId}`,
        method: 'GET',
        responseValidator: listEntryValidator,
      }),
    );
  }

  /**
   * Every list an entity currently sits on, as the membership rows Affinity
   * returns inline on the entity itself. This is the only route from an entity
   * (or from an entry id) to the LIST an entry belongs to — a list entry is
   * addressable only under its own list.
   */
  async getEntityListEntries({
    entityId,
    entityType,
  }: {
    entityId: number;
    entityType: 'organization' | 'person';
  }) {
    // Through the by-id getters, not a fetch of its own: this is the same
    // question ("what does this record look like now?"), and asking it by a
    // different route was one of the three GETs a single upsert made of one
    // organization.
    const entity =
      entityType === 'person'
        ? await this.getPersonById(entityId)
        : await this.getOrganisationById(entityId);
    return entity.list_entries ?? [];
  }

  async getExistingListEntryId({
    list,
    entityId,
    entityType,
  }: {
    list: { id: number };
    entityId: number;
    entityType: 'organization' | 'person';
  }) {
    const entries = await this.getEntityListEntries({ entityId, entityType });

    const entriesInThisList = entries.filter((entry) => entry.list_id === list.id);
    logger.info(`[AffinityV3] getExistingListEntryId: list ${list.id}, ${entries.length} entries on the record, ${entriesInThisList.length} on this list`);
    if (entriesInThisList.length) {
      return entriesInThisList[0].id;
    }

    return null;
  }

  async uploadEntityFile({
    entity,
    entityType = 'organization',
    file,
  }: {
    entity: { id: number };
    /** Which parent the file attaches to — POST /entity-files takes exactly one
     *  of organization_id / person_id / opportunity_id. Defaults to
     *  organization (the legacy call shape). */
    entityType?: 'organization' | 'person' | 'opportunity';
    /** One multipart part: Affinity takes a file in one request, so its length is declared first. */
    file: Pick<MultipartFile, 'filename' | 'contentType' | 'length' | 'source'>;
  }) {
    const paramKey = {
      organization: 'organization_id',
      person: 'person_id',
      opportunity: 'opportunity_id',
    }[entityType];

    return this.fetch({
      route: `/entity-files`,
      method: 'POST',
      multipart: multipartForm({ fields: { [paramKey]: entity.id.toString() }, files: [{ name: 'file', ...file }] }),
    });
  }

  /**
   * The workspace's WHOLE field catalog for one entity kind — the payload every
   * scoped view below is derived from, cached per credential.
   *
   * `entity_type` is the only narrowing Affinity itself does here; a list scope
   * has always been applied on our side, over this same array. So there is one
   * request per entity kind per workspace, and every list's view of it is a
   * filter in memory.
   */
  private allFields(type?: 'PERSON' | 'ORGANIZATION') {
    return this.cachedSchema(`fields:${type ?? 'ALL'}`, () =>
      this.fetch({
        route: '/fields',
        query: {
          with_modified_names: 'true',
          ...(type ? { entity_type: { PERSON: '0', ORGANIZATION: '1' }[type] } : {}),
        },
        method: 'GET',
        responseValidator: fieldsValidator.array(),
      }),
    );
  }

  /**
   * The fields a caller may address: every unscoped field, plus — when
   * `limitToListId` names a list — that list's own.
   *
   * The list filter is ours, not Affinity's, and it runs over the cached
   * catalog. It used to cost a second request (`getAllLists`) purely to turn a
   * list NAME into an id, on a path that already had the answer in hand.
   */
  async getFields({
    limitToListId,
    type,
  }: {
    limitToListId?: number | string;
    type?: 'PERSON' | 'ORGANIZATION';
  }) {
    const fields = await this.allFields(type);
    if (limitToListId == null) return [...fields];

    const lists = await this.getAllLists();
    const matchingList = lists.find(
      (list) => list.id === limitToListId || list.name === limitToListId,
    );

    return fields.filter((field) => {
      if (!field.list_id) return true;
      else if (matchingList) return field.list_id === matchingList.id;
      else return true;
    });
  }

  // ── Webhook subscriptions (max 3 per Affinity instance) ────────────────
  // POST /webhooks {webhook_url, subscriptions[]} / PUT /webhooks/{id} /
  // DELETE /webhooks/{id}. Deliveries arrive as {type, body, sent_at}; the
  // HMAC key is account-level (the profile API tab) and NOT returned here.

  async createWebhookSubscription({
    webhookUrl,
    subscriptions,
  }: {
    webhookUrl: string;
    subscriptions: string[];
  }) {
    return this.fetch({
      route: '/webhooks',
      method: 'POST',
      body: { webhook_url: webhookUrl, subscriptions },
      responseValidator: webhookSubscriptionValidator,
    });
  }

  async updateWebhookSubscription({
    id,
    subscriptions,
  }: {
    id: string;
    subscriptions: string[];
  }) {
    return this.fetch({
      route: `/webhooks/${id}`,
      method: 'PUT',
      body: { subscriptions },
      responseValidator: webhookSubscriptionValidator,
    });
  }

  async deleteWebhookSubscription(id: string) {
    await this.fetch({
      route: `/webhooks/${id}`,
      method: 'DELETE',
      responseValidator: z.unknown(),
    });
  }

  async getFieldValues({
    person_id,
    organization_id,
    list_entry_id,
  }: {
    person_id?: number;
    organization_id?: number;
    list_entry_id?: number;
  }) {
    const query: Record<string, string> = {};
    if (person_id) {
      query.person_id = person_id.toString();
    }
    if (organization_id) {
      query.organization_id = organization_id.toString();
    }
    if (list_entry_id) {
      query.list_entry_id = list_entry_id.toString();
    }

    const scope: ['person' | 'organization' | 'list-entry', number] | null = person_id
      ? ['person', person_id]
      : organization_id
        ? ['organization', organization_id]
        : list_entry_id
          ? ['list-entry', list_entry_id]
          : null;

    const read = () =>
      this.fetch({
        route: '/field-values',
        query,
        method: 'GET',
        responseValidator: fieldValuesValidator.array(),
      });

    // An unscoped query is every value in the workspace — not a question about
    // one record, and not something to remember.
    return scope ? this.memo.read(this.fieldValuesKey(scope[0], scope[1]), read) : read();
  }

  /** A failed write PROPAGATES. Whether a field that did not land is fatal is
   *  the caller's policy, and a caller that never hears about it has no policy
   *  at all — which is what a swallow here silently imposed on everyone. */
  async updateFieldValue({ id, value }: { id: number; value: unknown }) {
    // Affinity answers with the row as it now stands, which names the record it
    // sits on. An answer that does not is no reason to fail a write that
    // landed — it only means every answer goes.
    const row = await this.fetch({
      route: `/field-values/${id}`,
      method: 'PUT',
      body: { value },
      responseValidator: fieldValueOwnerValidator,
    });
    this.forgetFieldValuesOf(row ?? null);
    return row;
  }

  /** Remove a field value outright. Affinity has no "clear this field" verb —
   *  a value row IS the value, so deleting the row is how a single-valued
   *  reference is emptied and how one target leaves a multi-valued one. */
  async deleteFieldValue({ id }: { id: number }) {
    const result = await this.fetch({
      route: `/field-values/${id}`,
      method: 'DELETE',
      responseValidator: z.unknown(),
    });
    this.forgetFieldValues();
    return result;
  }

  async createFieldValue({
    field_id,
    entity_id,
    value,
    list_entry_id,
  }: {
    field_id: number;
    entity_id: number;
    list_entry_id?: number;
    value: unknown;
  }) {
    const result = await this.fetch({
      route: '/field-values',
      method: 'POST',
      body: {
        field_id,
        entity_id,
        list_entry_id,
        value,
      },
      payloadValidator: z.object({
        field_id: z.number(),
        entity_id: z.number(),
        list_entry_id: z.number().optional(),
        value: z.any().optional(),
      }),
    });
    this.forgetFieldValuesOf({ entity_id, list_entry_id });
    return result;
  }

  async createNote({
    organization_id,
    organization_ids,
    person_ids,
    opportunity_ids,
    parent_id,
    content,
    type,
  }: {
    /** Legacy single-org shape — merged into `organization_ids`. */
    organization_id?: number;
    organization_ids?: number[];
    person_ids?: number[];
    opportunity_ids?: number[];
    /** Reply threading: create this note as a reply to an existing note. Per
     *  the API, entity associations are ignored when `parent_id` is set —
     *  only the parent note carries them. */
    parent_id?: number;
    content: string;
    type?: number;
  }) {
    const orgIds = [
      ...new Set([
        ...(organization_ids ?? []),
        ...(organization_id != null ? [organization_id] : []),
      ]),
    ];
    try {
      return await this.fetch({
        route: '/notes',
        method: 'POST',
        body: {
          ...(orgIds.length ? { organization_ids: orgIds } : {}),
          ...(person_ids?.length ? { person_ids } : {}),
          ...(opportunity_ids?.length ? { opportunity_ids } : {}),
          ...(parent_id != null ? { parent_id } : {}),
          content,
          ...(type != null ? { type } : {}),
        },
        responseValidator: noteValidator.passthrough(),
      });
    } catch (e) {
      // A parent merged away was named by its old id, so the note was written to no record.
      if (e instanceof AffinityMergedEntityError) throw new WriteNotAppliedError(`Affinity Error: 422: ${e.message}`, { status: 422, cause: e });
      throw e;
    }
  }

  /**
   * Enumerate notes — workspace-wide when no filter is given (GET /notes
   * "returns all the note resources available to you"), or scoped to one
   * person / organization / opportunity. Every page either way.
   */
  async listNotes(
    filter: { personId?: number; organizationId?: number; opportunityId?: number } = {},
  ) {
    const query: Record<string, string> = {};
    if (filter.personId != null) query.person_id = String(filter.personId);
    if (filter.organizationId != null) query.organization_id = String(filter.organizationId);
    if (filter.opportunityId != null) query.opportunity_id = String(filter.opportunityId);
    return this.fetchAllPages({
      route: '/notes',
      query,
      pageValidator: z.object({
        notes: noteValidator.passthrough().array(),
        next_page_token: z.string().nullish(),
      }),
      select: (page) => page.notes,
    });
  }

  async getNoteById(id: number) {
    return this.fetch({
      route: `/notes/${id}`,
      method: 'GET',
      responseValidator: noteValidator.passthrough(),
    });
  }

  /**
   * Enumerate entity files — workspace-wide (GET /entity-files "returns all
   * entity files within your organization") or scoped to one person /
   * organization / opportunity. Every page either way.
   */
  async listEntityFiles(
    filter: { personId?: number; organizationId?: number; opportunityId?: number } = {},
  ) {
    const query: Record<string, string> = {};
    if (filter.personId != null) query.person_id = String(filter.personId);
    if (filter.organizationId != null) query.organization_id = String(filter.organizationId);
    if (filter.opportunityId != null) query.opportunity_id = String(filter.opportunityId);
    return this.fetchAllPages({
      route: '/entity-files',
      query,
      pageValidator: z.object({
        entity_files: entityFileValidator.passthrough().array(),
        next_page_token: z.string().nullish(),
      }),
      select: (page) => page.entity_files,
    });
  }

  /**
   * Enumerate the instance's opportunities — GET /opportunities without a
   * `term` returns the workspace's own records, every page of them.
   */
  async listOpportunities({ term }: { term?: string } = {}) {
    return this.fetchAllPages({
      route: '/opportunities',
      ...(term ? { query: { term } } : {}),
      pageValidator: z.object({
        opportunities: opportunityValidator.passthrough().array(),
        next_page_token: z.string().nullish(),
      }),
      select: (page) => page.opportunities,
    });
  }

  async getOpportunityById(id: number) {
    return this.fetch({
      route: `/opportunities/${id}`,
      method: 'GET',
      responseValidator: opportunityValidator.passthrough(),
    });
  }

  /**
   * Enumerate reminders — workspace-wide (GET /reminders has no required
   * params) or scoped to one person / organization / opportunity. Every page
   * either way.
   */
  async listReminders(
    filter: { personId?: number; organizationId?: number; opportunityId?: number } = {},
  ) {
    const query: Record<string, string> = {};
    if (filter.personId != null) query.person_id = String(filter.personId);
    if (filter.organizationId != null) query.organization_id = String(filter.organizationId);
    if (filter.opportunityId != null) query.opportunity_id = String(filter.opportunityId);
    return this.fetchAllPages({
      route: '/reminders',
      query,
      pageValidator: z.object({
        reminders: reminderValidator.array(),
        next_page_token: z.string().nullish(),
      }),
      select: (page) => page.reminders,
    });
  }

  /**
   * Relationship strengths for an EXTERNAL person (GET
   * /relationships-strengths — `external_id` required, `internal_id`
   * optional). Returns every internal↔external pair when `internalId` is
   * omitted; pairs with no interaction history have no row at all.
   */
  async getRelationshipStrengths({
    externalId,
    internalId,
  }: {
    externalId: number;
    internalId?: number;
  }) {
    const query: Record<string, string> = { external_id: String(externalId) };
    if (internalId != null) query.internal_id = String(internalId);
    return this.fetch({
      route: '/relationships-strengths',
      query,
      method: 'GET',
      responseValidator: relationshipStrengthValidator.array(),
    });
  }

  /**
   * Interactions of ONE type for ONE entity over a time range (GET
   * /interactions: `type`, `start_time`, `end_time` are required; exactly one
   * of person_id / organization_id / opportunity_id must be given; the range
   * must not exceed one year). The response keys its array by the interaction
   * kind (`emails` for type 3 is the documented example; the docs never name
   * the other keys), so the parse is deliberately tolerant: take the single
   * array the envelope carries, whatever it is called.
   */
  async listInteractions({
    type,
    personId,
    organizationId,
    opportunityId,
    startTime,
    endTime,
  }: {
    type: InteractionType;
    personId?: number;
    organizationId?: number;
    opportunityId?: number;
    startTime: Date;
    endTime: Date;
  }): Promise<AffinityInteraction[]> {
    const query: Record<string, string> = {
      type: String(type),
      start_time: startTime.toISOString(),
      end_time: endTime.toISOString(),
    };
    if (personId != null) query.person_id = String(personId);
    if (organizationId != null) query.organization_id = String(organizationId);
    if (opportunityId != null) query.opportunity_id = String(opportunityId);
    const limit = this.interactionPages();
    const interactions: AffinityInteraction[] = [];
    const tokens = new Set<string>();
    let token: string | undefined;
    for (let page = 1; ; page += 1) {
      const envelope = await this.fetch({
        route: '/interactions',
        query: token !== undefined ? { ...query, page_token: token } : query,
        method: 'GET',
        responseValidator: z.record(z.string(), z.unknown()),
      });
      const rows = Object.entries(envelope).find(
        ([key, value]) => key !== 'next_page_token' && Array.isArray(value),
      )?.[1];
      if (Array.isArray(rows)) interactions.push(...interactionValidator.array().parse(rows));
      const next = envelope.next_page_token;
      if (typeof next !== 'string' || next === '') return interactions;
      const what = `the interactions of type ${String(type)} between ${startTime.toISOString()} and ${endTime.toISOString()}`;
      if (tokens.has(next)) {
        throw new Error(`AffinityAdapter: reading ${what} was given the same page token twice, after ${page} pages and ${interactions.length} interactions, so it cannot tell where the rest is.`);
      }
      if (page >= limit) {
        throw new Error(`AffinityAdapter: reading ${what} stopped after ${page} pages (${interactions.length} interactions) with more still to read. Raise the setting interaction_pages (now ${limit}) to read more.`);
      }
      tokens.add(next);
      token = next;
    }
  }
}

const whoamiValidator = z.object({
  tenant: z.object({
    id: z.number(),
    name: z.string(),
    subdomain: z.string(),
  }),
  user: z.object({
    id: z.number(),
    firstName: z.string(),
    lastName: z.string(),
    email: z.string(),
  }),
  grant: z.object({
    type: z.string(),
    scope: z.string(),
    createdAt: z.string(),
  }),
});

/** A key and a base address are two things: spelled together with a separator, a key that holds the separator could name another credential's shape. */
const shapeKeyOf = (apiKey: string, baseUrl: string | undefined): string => JSON.stringify([apiKey, baseUrl ?? null]);
const shapesByCredential = new Map<string, WorkspaceShape>();

function dropSpentShapes(): void {
  const now = Date.now();
  for (const [credential, shape] of shapesByCredential) {
    // A shape with nothing in it yet is a client about to load: dropping it would split the clients that share it.
    if (shape.size === 0) continue;
    for (const [name, entry] of shape) if (now - entry.at >= (entry.ttl ?? DEFAULT_SCHEMA_CACHE_SECONDS * 1000)) shape.delete(name);
    if (shape.size === 0) shapesByCredential.delete(credential);
  }
}

/** A client for one call of the module, over that call's fetch. The
 *  workspace's shape is shared by every client of the same key, so a call pays
 *  for it once in five minutes; what a client reads otherwise is its own. */
const getAffinityClient = (apiKey: string, baseUrl: string | undefined, options: { fetch: StreamingFetch; heldShapes?: () => number } & Pick<AffinityClientOptions, 'searchRecords' | 'interactionPages' | 'schemaCacheSeconds' | 'refusedKeySeconds' | 'pageSize'>): AffinityAPIClient => {
  const cacheKey = shapeKeyOf(apiKey, baseUrl);
  dropSpentShapes();
  let shape = shapesByCredential.get(cacheKey);
  if (shape) {
    // Insertion order is the eviction order, so a credential in use moves to the back.
    shapesByCredential.delete(cacheKey);
    shapesByCredential.set(cacheKey, shape);
  } else {
    // The cap (`held_shapes`, 256 by default) is what a host serving many credentials holds at most: a shape is a field catalog, so 256 of them is a few megabytes, and a credential dropped early only pays for its shape again.
    if (shapesByCredential.size >= (options.heldShapes?.() ?? DEFAULT_HELD_SHAPES)) {
      const oldest = shapesByCredential.keys().next();
      if (!oldest.done) shapesByCredential.delete(oldest.value);
    }
    shape = new Map();
    shapesByCredential.set(cacheKey, shape);
  }
  return new AffinityAPIClient({
    apiKey,
    baseUrl,
    fetch: options.fetch,
    shape,
    searchRecords: options.searchRecords,
    interactionPages: options.interactionPages,
    schemaCacheSeconds: options.schemaCacheSeconds,
    refusedKeySeconds: options.refusedKeySeconds,
    pageSize: options.pageSize,
  });
};

/**
 * Forget what we know about the workspace behind these credentials.
 *
 * A key being (re)connected is a person telling us their Affinity changed —
 * and a reconnect with the SAME key lands on the very shape that is holding
 * the old answer. A key we have never used has nothing to forget.
 */
const forgetAffinityWorkspace = (apiKey: string, baseUrl?: string): void => {
  const cacheKey = shapeKeyOf(apiKey, baseUrl);
  shapesByCredential.get(cacheKey)?.clear();
};

const heldShapeCount = (): number => shapesByCredential.size;

export {
  DEFAULT_HELD_SHAPES as MAX_HELD_SHAPES,
  heldShapeCount,
  AFFINITY_LIMITS,
  AffinityAPIClient,
  type AffinityClientOptions,
  AffinityMergedEntityError,
  endsTheCall,
  isHostStop,
  AffinityRequestError,
  AffinityWriteRefusedError,
  isDomainRefusal,
  forgetAffinityWorkspace,
  getAffinityClient,
  affinityCredsParser,
  organisationValidator,
  personValidator,
  locationFieldValue,
  fieldsValidator,
  valueType,
  FieldValue,
  INTERACTION_TYPE,
  InteractionType,
  AffinityInteraction,
};
