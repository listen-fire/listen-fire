// Pipedrive REST client (API v2) and the normalisation of its objects into the
// flat payloads positions carry. It reaches Pipedrive through the fetch and the
// log its host hands the module, never the process's own.
//
// v2 lists with a cursor (`additional_data.next_cursor`), answers
// `{ success, data, additional_data }`, and gives a record's links as plain
// ids (`person_id`, `org_id`), not the embedded objects v1 did.

import { z } from 'zod';

import type { ModuleLog } from 'module-kit/define';
import { retryingFetch, type RetryFetchOptions } from 'module-kit/retry_fetch';

import type { PipedriveContactEntry, PipedriveDealPayload, PipedriveOrganizationPayload, PipedrivePersonPayload } from './types';

export const PIPEDRIVE_DEFAULT_BASE_URL = 'https://api.pipedrive.com';
/** v2 lives under /api/v2: without the /api, Pipedrive answers 404. */
const API = '/api/v2';
/** Pipedrive's most per page. */
const PAGE_SIZE = 500;

/** Stored Pipedrive credential: the personal API token (Pipedrive: Personal
 *  preferences, API), sent as the `x-api-token` header. */
export const pipedriveCredsParser = z.object({ apiToken: z.string().min(1) });

export class PipedriveApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
    readonly body: string,
  ) {
    super(message);
    this.name = 'PipedriveApiError';
  }
}

export type PipedriveObject = Record<string, unknown>;

export function isObject(value: unknown): value is PipedriveObject {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function text(o: PipedriveObject, key: string): string | null {
  const value = o[key];
  return typeof value === 'string' && value !== '' ? value : null;
}

function count(o: PipedriveObject, key: string): number | null {
  const value = o[key];
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function flag(o: PipedriveObject, key: string): boolean | null {
  const value = o[key];
  return typeof value === 'boolean' ? value : null;
}

/** A record id (an integer on the wire) as the string positions use. */
function idText(o: PipedriveObject, key: string): string | null {
  const value = o[key];
  if (typeof value === 'number' && Number.isInteger(value)) return String(value);
  if (typeof value === 'string' && value !== '') return value;
  // A v1-shaped link arrives embedded: `{ value: 7, name: … }`.
  if (isObject(value)) return idText(value, 'value');
  return null;
}

function contactEntries(value: unknown): PipedriveContactEntry[] {
  if (!Array.isArray(value)) return [];
  return value.filter(isObject).flatMap((entry) => {
    const held = text(entry, 'value');
    return held === null ? [] : [{ value: held, primary: entry['primary'] === true, label: text(entry, 'label') }];
  });
}

const primaryOf = (entries: PipedriveContactEntry[]): string | null => (entries.find((entry) => entry.primary) ?? entries[0])?.value ?? null;

export function normalizeDeal(o: PipedriveObject): PipedriveDealPayload {
  return {
    id: idText(o, 'id') ?? '',
    title: text(o, 'title'),
    value: count(o, 'value'),
    currency: text(o, 'currency'),
    status: text(o, 'status'),
    stage_id: count(o, 'stage_id'),
    pipeline_id: count(o, 'pipeline_id'),
    owner_id: count(o, 'owner_id'),
    probability: count(o, 'probability'),
    expected_close_date: text(o, 'expected_close_date'),
    add_time: text(o, 'add_time'),
    update_time: text(o, 'update_time'),
    close_time: text(o, 'close_time'),
    won_time: text(o, 'won_time'),
    lost_time: text(o, 'lost_time'),
    lost_reason: text(o, 'lost_reason'),
    is_archived: flag(o, 'is_archived'),
    person_id: idText(o, 'person_id'),
    org_id: idText(o, 'org_id'),
  };
}

export function normalizePerson(o: PipedriveObject): PipedrivePersonPayload {
  const emails = contactEntries(o['emails']);
  const phones = contactEntries(o['phones']);
  return {
    id: idText(o, 'id') ?? '',
    name: text(o, 'name'),
    first_name: text(o, 'first_name'),
    last_name: text(o, 'last_name'),
    email: primaryOf(emails),
    emails,
    phone: primaryOf(phones),
    phones,
    job_title: text(o, 'job_title'),
    owner_id: count(o, 'owner_id'),
    add_time: text(o, 'add_time'),
    update_time: text(o, 'update_time'),
    org_id: idText(o, 'org_id'),
  };
}

export function normalizeOrganization(o: PipedriveObject): PipedriveOrganizationPayload {
  const address = isObject(o['address']) ? text(o['address'], 'value') : null;
  return {
    id: idText(o, 'id') ?? '',
    name: text(o, 'name'),
    website: text(o, 'website'),
    address,
    owner_id: count(o, 'owner_id'),
    add_time: text(o, 'add_time'),
    update_time: text(o, 'update_time'),
  };
}

export interface PipedriveClientOptions {
  apiToken: string;
  /** The origin, without a trailing slash; the dev loop's fake replaces the default. */
  baseUrl?: string;
  fetch: typeof fetch;
  log: ModuleLog;
  retry?: RetryFetchOptions;
}

/** What `POST /persons` takes, in Pipedrive's own names. */
export interface PipedriveNewPerson {
  name: string;
  emails?: Array<{ value: string; primary: boolean; label?: string }>;
  phones?: Array<{ value: string; primary: boolean; label?: string }>;
  org_id?: number;
  owner_id?: number;
}

export class PipedriveClient {
  private readonly base: string;
  private readonly apiToken: string;
  private readonly fetchImpl: typeof fetch;
  /** Not retried: a retried create may add a second person. */
  private readonly rawFetch: typeof fetch;

  constructor(options: PipedriveClientOptions) {
    this.base = (options.baseUrl ?? PIPEDRIVE_DEFAULT_BASE_URL).replace(/\/+$/, '');
    this.apiToken = options.apiToken;
    this.rawFetch = options.fetch;
    this.fetchImpl = retryingFetch(options.fetch, {
      ...options.retry,
      onRetry: (note) => options.log.warn(`[pipedrive] ${note.because}; retry ${note.attempt}/${note.of} in ${note.waitMs}ms`),
    });
  }

  private async send(path: string, init: { method: 'GET' | 'POST'; body?: unknown }): Promise<unknown> {
    const url = `${this.base}${API}${path}`;
    const headers: Record<string, string> = { 'x-api-token': this.apiToken, Accept: 'application/json', 'User-Agent': 'listen-fire' };
    if (init.body !== undefined) headers['Content-Type'] = 'application/json';
    const res = await (init.method === 'GET' ? this.fetchImpl : this.rawFetch)(url, {
      method: init.method,
      headers,
      ...(init.body !== undefined ? { body: JSON.stringify(init.body) } : {}),
    });
    const body = await res.text();
    if (!res.ok) throw new PipedriveApiError(res.status, refusal(res.status, body, path), body);
    try {
      return JSON.parse(body) as unknown;
    } catch {
      throw new PipedriveApiError(res.status, `Pipedrive answered ${path} with a body that is not JSON`, body);
    }
  }

  private async one(path: string, init: { method: 'GET' | 'POST'; body?: unknown } = { method: 'GET' }): Promise<PipedriveObject> {
    const answer = await this.send(path, init);
    const data = isObject(answer) ? answer['data'] : undefined;
    if (!isObject(data)) throw new PipedriveApiError(200, `Pipedrive answered ${path} without a record in data`, JSON.stringify(answer));
    return data;
  }

  /** Every page of a listing, or the first `limit` rows, by cursor. */
  private async list(path: string, limit?: number): Promise<PipedriveObject[]> {
    const rows: PipedriveObject[] = [];
    let cursor: string | undefined;
    for (;;) {
      const size = limit !== undefined ? Math.min(PAGE_SIZE, Math.max(limit - rows.length, 0)) : PAGE_SIZE;
      if (size === 0) break;
      const params = new URLSearchParams({ limit: String(size) });
      if (cursor !== undefined) params.set('cursor', cursor);
      const page = await this.send(`${path}?${params}`, { method: 'GET' });
      const data = isObject(page) && Array.isArray(page['data']) ? page['data'].filter(isObject) : [];
      rows.push(...data);
      const extra = isObject(page) ? page['additional_data'] : undefined;
      const next = isObject(extra) ? extra['next_cursor'] : undefined;
      cursor = typeof next === 'string' && next !== '' ? next : undefined;
      if (cursor === undefined) break;
    }
    return limit !== undefined ? rows.slice(0, limit) : rows;
  }

  listDeals(limit?: number): Promise<PipedriveObject[]> {
    return this.list('/deals', limit);
  }

  listPersons(limit?: number): Promise<PipedriveObject[]> {
    return this.list('/persons', limit);
  }

  listOrganizations(limit?: number): Promise<PipedriveObject[]> {
    return this.list('/organizations', limit);
  }

  getDeal(id: string): Promise<PipedriveObject> {
    return this.one(`/deals/${encodeURIComponent(id)}`);
  }

  getPerson(id: string): Promise<PipedriveObject> {
    return this.one(`/persons/${encodeURIComponent(id)}`);
  }

  getOrganization(id: string): Promise<PipedriveObject> {
    return this.one(`/organizations/${encodeURIComponent(id)}`);
  }

  createPerson(person: PipedriveNewPerson): Promise<PipedriveObject> {
    return this.one('/persons', { method: 'POST', body: person });
  }
}

/** What a refused call says, with what the author can do about it. */
function refusal(status: number, body: string, path: string): string {
  const said = (() => {
    try {
      const parsed: unknown = JSON.parse(body);
      const error = isObject(parsed) ? parsed['error'] : undefined;
      return typeof error === 'string' ? error : body.slice(0, 200);
    } catch {
      return body.slice(0, 200);
    }
  })();
  if (status === 401) return `Pipedrive refused the API token (401): check the apiToken of the @lf/pipedrive credential. ${said}`.trim();
  if (status === 403) return `Pipedrive refused ${path} (403): the token's user lacks permission for it. ${said}`.trim();
  if (status === 404) return `Pipedrive has no ${path} (404). ${said}`.trim();
  if (status === 429) return `Pipedrive's rate limit for this token is spent (429). ${said}`.trim();
  return `Pipedrive API ${status}: ${said}`;
}
