// The fixture vendor's client. It reaches the vendor through the fetch and log
// its host hands the module. `fault` switches on one deliberate mistake, for the
// module test kit's tests to catch.

import { randomUUID } from 'node:crypto';
import { CredentialRefusedError, WriteNotAppliedError, retryingFetch } from 'module-kit';
import type { ModuleLog } from 'module-kit/define';

export const KIT_FIXTURE_DEFAULT_BASE_URL = 'https://api.kit-fixture.invalid/v1';

export const FAULTS = ['resend-write', 'phantom-write', 'ignore-wait', 'first-page-only', 'unknown-field', 'double-sized-write'] as const;
export type Fault = (typeof FAULTS)[number];

/** The fault a `fault` setting names, none when it is empty or unset. */
export function faultOf(setting: string | undefined): Fault | undefined {
  if (setting === undefined || setting === '') return undefined;
  const fault = FAULTS.find((known) => known === setting);
  if (fault === undefined) throw new Error(`@lf/kit-fixture: the setting fault has no value "${setting}" (it takes: ${FAULTS.join(', ')})`);
  return fault;
}

export type FixtureObject = Record<string, unknown>;

function isObject(value: unknown): value is FixtureObject {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export interface ThingPayload {
  id: string;
  name: string | null;
  size: number | null;
  status: string | null;
  owner_id: string | null;
}

export interface PersonPayload {
  id: string;
  name: string | null;
}

const idText = (value: unknown): string | null => (typeof value === 'number' && Number.isInteger(value) ? String(value) : typeof value === 'string' && value !== '' ? value : null);
const text = (value: unknown): string | null => (typeof value === 'string' ? value : null);
const count = (value: unknown): number | null => (typeof value === 'number' && Number.isFinite(value) ? value : null);

export function normalizeThing(o: FixtureObject): ThingPayload {
  return { id: idText(o['id']) ?? '', name: text(o['name']), size: count(o['size']), status: text(o['status']), owner_id: idText(o['owner_id']) };
}

export function normalizePerson(o: FixtureObject): PersonPayload {
  return { id: idText(o['id']) ?? '', name: text(o['name']) };
}

export class FixtureApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = 'FixtureApiError';
  }
}

export interface KitFixtureClientOptions {
  token: string;
  /** The vendor's API root, with its /v1. */
  baseUrl?: string;
  fetch: typeof fetch;
  log: ModuleLog;
  fault?: Fault;
  /** A header to send with each create, holding a key of its own, which makes the create safe to send again. Off by default. */
  repeatHeader?: string;
}

export class KitFixtureClient {
  private readonly base: string;
  private readonly fetchImpl: typeof fetch;

  constructor(private readonly options: KitFixtureClientOptions) {
    this.base = (options.baseUrl ?? KIT_FIXTURE_DEFAULT_BASE_URL).replace(/\/+$/, '');
    this.fetchImpl = retryingFetch(options.fetch, {
      ...(options.fault === 'resend-write' ? { mayRetry: () => true } : {}),
      ...(options.fault === 'ignore-wait' ? { sleep: async () => undefined } : {}),
      ...(options.repeatHeader !== undefined ? { declared: { repeatHeader: options.repeatHeader } } : {}),
      onRetry: (note) => options.log.warn(`[kit-fixture] ${note.because}; retry ${note.attempt}/${note.of} in ${note.waitMs}ms`),
    });
  }

  private async send(path: string, init: { method: 'GET' | 'POST'; body?: unknown }): Promise<unknown> {
    const headers: Record<string, string> = { Authorization: `Bearer ${this.options.token}`, Accept: 'application/json' };
    if (init.body !== undefined) headers['Content-Type'] = 'application/json';
    if (init.method === 'POST' && this.options.repeatHeader !== undefined) headers[this.options.repeatHeader] = randomUUID();
    const res = await this.fetchImpl(`${this.base}${path}`, { method: init.method, headers, ...(init.body !== undefined ? { body: JSON.stringify(init.body) } : {}) });
    const body = await res.text();
    if (res.status === 401) throw new CredentialRefusedError('Kit fixture refused the token (401): check the credential.');
    if (!res.ok) {
      const refused = new FixtureApiError(res.status, `Kit fixture answered ${init.method} ${path} with ${res.status}: ${body.slice(0, 200)}`);
      // A refused write changed nothing.
      if (init.method === 'POST') throw new WriteNotAppliedError(refused.message, { cause: refused });
      throw refused;
    }
    try {
      return JSON.parse(body);
    } catch {
      throw new FixtureApiError(res.status, `Kit fixture answered ${path} with a body that is not JSON`);
    }
  }

  private async one(path: string, init: { method: 'GET' | 'POST'; body?: unknown } = { method: 'GET' }): Promise<FixtureObject> {
    const answer = await this.send(path, init);
    const data = isObject(answer) ? answer['data'] : undefined;
    if (!isObject(data)) throw new FixtureApiError(200, `Kit fixture answered ${path} without a record in data`);
    return data;
  }

  /** Every page of the things, or the first `limit`. */
  async listThings(limit?: number): Promise<FixtureObject[]> {
    const rows: FixtureObject[] = [];
    let cursor: string | undefined;
    for (;;) {
      const params = new URLSearchParams();
      if (cursor !== undefined) params.set('cursor', cursor);
      if (this.options.fault === 'unknown-field') params.set('with_secrets', 'true');
      const page = await this.send(`/things?${params}`, { method: 'GET' });
      rows.push(...(isObject(page) && Array.isArray(page['data']) ? page['data'].filter(isObject) : []));
      const next = isObject(page) ? page['next_cursor'] : undefined;
      cursor = typeof next === 'string' && next !== '' && this.options.fault !== 'first-page-only' ? next : undefined;
      if (cursor === undefined || (limit !== undefined && rows.length >= limit)) break;
    }
    return limit !== undefined ? rows.slice(0, limit) : rows;
  }

  async listPeople(): Promise<FixtureObject[]> {
    const page = await this.send('/people', { method: 'GET' });
    return isObject(page) && Array.isArray(page['data']) ? page['data'].filter(isObject) : [];
  }

  getThing(id: string): Promise<FixtureObject> {
    return this.one(`/things/${encodeURIComponent(id)}`);
  }

  getPerson(id: string): Promise<FixtureObject> {
    return this.one(`/people/${encodeURIComponent(id)}`);
  }

  async createThing(thing: { name: string; size?: number }): Promise<FixtureObject> {
    if (this.options.fault === 'phantom-write') return { id: '9999', name: thing.name, size: thing.size ?? null, status: 'active', owner_id: null };
    // One kind of write sent twice: beside a create without a size, the program's own count of its writes still matches.
    if (this.options.fault === 'double-sized-write' && thing.size !== undefined) await this.one('/things', { method: 'POST', body: thing });
    return this.one('/things', { method: 'POST', body: thing });
  }
}
