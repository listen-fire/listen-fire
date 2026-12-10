// A fake Pipedrive API (v2) for the module's tests and listen-fire's, served on
// a loopback port at the root (as api.pipedrive.com is), written from
// Pipedrive's public API documentation. It answers what this module calls:
// listing deals, persons and organizations (`/api/v2/<kind>`, ordered by id,
// `{ success, data, additional_data: { next_cursor } }`, paged by `limit` (at
// most 500) and an opaque `cursor`), retrieving one (`/api/v2/<kind>/<id>`,
// a 404 with Pipedrive's error body for none) and adding a person
// (`POST /api/v2/persons`, which takes `name` or `first_name` and `last_name`,
// and `emails`, `phones`, `org_id`, `owner_id`). A wrong or missing
// `x-api-token` is answered 401; the old `?api_token=` query is not read, as v2
// does not read it.

import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';

export type Json = Record<string, unknown>;

export interface FakePipedriveRequest {
  method: string;
  /** Path and query, as sent. */
  path: string;
  token: string | undefined;
  body: unknown;
}

export interface FakePipedrive {
  url: string;
  requests: FakePipedriveRequest[];
  deal(object: Json): void;
  person(object: Json): void;
  organization(object: Json): void;
  /** What the account holds now. */
  persons(): Json[];
  close(): Promise<void>;
}

const KINDS = ['deals', 'persons', 'organizations'] as const;
type Kind = (typeof KINDS)[number];

function isKind(value: string | undefined): value is Kind {
  return (KINDS as readonly string[]).includes(value ?? '');
}

const DEFAULT_PAGE_LIMIT = 500;

/** A person as Pipedrive stores one from an add request. */
function personFrom(id: number, body: Json, now: string): Json {
  const given = [body['first_name'], body['last_name']].filter((part): part is string => typeof part === 'string');
  return {
    id,
    name: typeof body['name'] === 'string' ? body['name'] : given.join(' '),
    first_name: typeof body['first_name'] === 'string' ? body['first_name'] : null,
    last_name: typeof body['last_name'] === 'string' ? body['last_name'] : null,
    owner_id: typeof body['owner_id'] === 'number' ? body['owner_id'] : 1,
    org_id: typeof body['org_id'] === 'number' ? body['org_id'] : null,
    emails: Array.isArray(body['emails']) ? body['emails'] : [],
    phones: Array.isArray(body['phones']) ? body['phones'] : [],
    add_time: now,
    update_time: null,
    is_deleted: false,
    visible_to: 3,
    label_ids: [],
    custom_fields: {},
  };
}

export async function startFakePipedrive(options: { apiToken: string; port?: number; pageLimit?: number }): Promise<FakePipedrive> {
  const store: Record<Kind, Json[]> = { deals: [], persons: [], organizations: [] };
  const requests: FakePipedriveRequest[] = [];
  let nextPersonId = 1000;
  // A vendor with a page limit of its own answers fewer records than asked for.
  const pageLimit = options.pageLimit ?? DEFAULT_PAGE_LIMIT;

  const server = createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on('data', (chunk: Buffer) => chunks.push(chunk));
    req.on('end', () => {
      const path = req.url ?? '/';
      const header = (name: string) => {
        const value = req.headers[name];
        return Array.isArray(value) ? value[0] : value;
      };
      const raw = Buffer.concat(chunks).toString('utf8');
      let body: unknown = raw === '' ? undefined : raw;
      try {
        body = raw === '' ? undefined : JSON.parse(raw);
      } catch {
        // Kept as text: the add below refuses it.
      }
      requests.push({ method: req.method ?? 'GET', path, token: header('x-api-token'), body });
      const send = (status: number, answer: unknown) => {
        res.writeHead(status, { 'content-type': 'application/json' });
        res.end(JSON.stringify(answer));
      };
      const error = (status: number, message: string) => send(status, { success: false, error: message, error_info: 'Please check developers.pipedrive.com for more information about Pipedrive API.', errorCode: status, data: null, additional_data: null });
      if (header('x-api-token') !== options.apiToken) return error(401, 'unauthorized access');
      const url = new URL(path, 'http://fake');
      const [, api, version, kind, id, ...rest] = url.pathname.split('/');
      if (api !== 'api' || version !== 'v2' || !isKind(kind) || rest.length > 0) return error(404, 'Not Found');

      if (req.method === 'POST') {
        if (kind !== 'persons' || id !== undefined) return error(404, 'Not Found');
        const fields = typeof body === 'object' && body !== null && !Array.isArray(body) ? (body as Json) : {};
        const hasName = typeof fields['name'] === 'string' && fields['name'] !== '';
        const hasParts = typeof fields['first_name'] === 'string' && typeof fields['last_name'] === 'string';
        if (!hasName && !hasParts) return error(400, 'name or first_name and last_name is required');
        const person = personFrom(nextPersonId++, fields, new Date().toISOString());
        store.persons.push(person);
        return send(200, { success: true, data: person });
      }
      if (req.method !== 'GET') return error(405, 'Method Not Allowed');

      if (id !== undefined && id !== '') {
        const found = store[kind].find((object) => String(object['id']) === decodeURIComponent(id));
        return found !== undefined ? send(200, { success: true, data: found }) : error(404, `${kind.replace(/s$/, '')} not found`);
      }
      const all = [...store[kind]].sort((a, b) => Number(a['id']) - Number(b['id']));
      const requested = Number(url.searchParams.get('limit') ?? '100');
      const limit = Math.min(Number.isInteger(requested) && requested > 0 ? requested : 100, pageLimit);
      // The cursor is opaque to a client; here it is the offset, in base64.
      const cursor = url.searchParams.get('cursor');
      const start = cursor === null ? 0 : Number(Buffer.from(cursor, 'base64').toString('utf8'));
      const data = all.slice(start, start + limit);
      const next = start + limit < all.length ? Buffer.from(String(start + limit)).toString('base64') : null;
      return send(200, { success: true, data, additional_data: { next_cursor: next } });
    });
  });
  await new Promise<void>((listening) => server.listen(options.port ?? 0, '127.0.0.1', listening));
  const { port } = server.address() as AddressInfo;
  const add = (kind: Kind) => (object: Json) => {
    store[kind] = [...store[kind].filter((held) => held['id'] !== object['id']), object];
  };
  return {
    url: `http://127.0.0.1:${port}`,
    requests,
    deal: add('deals'),
    person: add('persons'),
    organization: add('organizations'),
    persons: () => [...store.persons],
    close: () => new Promise<void>((closed) => server.close(() => closed())),
  };
}
