// The fixture vendor, by hand: node's http server, no framework.
//   node --require tsx/cjs fake.ts [port]
// Prints `listening http://127.0.0.1:<port>/v1` once it answers. Set
// KIT_FIXTURE_FAKE_FAULT=extra-field to make every thing it answers carry a
// field the vendor's description does not list. Set KIT_FIXTURE_FAKE_IDS=words to
// give its records words for ids (`ada`, `anvil`), as a real account's names can be.
// Set KIT_FIXTURE_FAKE_THINGS=<n> to add n more things, owned by nobody, after the
// five, and KIT_FIXTURE_FAKE_PAGE_SIZE=<n> to answer up to n things a page.
// Set KIT_FIXTURE_FAKE_ACCOUNT_FIELD=<name> to give every thing a field of that name, as a real
// account's own column would be.
// Set KIT_FIXTURE_FAKE_REPEAT_HEADER=<header> to honour a create's repeat header.

import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';

export const TOKEN = 'kit-fixture-token';
const PAGE_SIZE = Number(process.env['KIT_FIXTURE_FAKE_PAGE_SIZE'] ?? '2') || 2;

interface Thing {
  id: string;
  name: string;
  size: number;
  status: 'active';
  owner_id: string | null;
}

const words = process.env['KIT_FIXTURE_FAKE_IDS'] === 'words';
// The header whose key makes a create safe to send again: a create with a key the fake has seen answers the thing that key made.
const REPEAT_HEADER = process.env['KIT_FIXTURE_FAKE_REPEAT_HEADER'] || undefined;
const madeBy = new Map<string, Thing>();
const ada = words ? 'ada' : '1';
const grace = words ? 'grace' : '2';

const people = [
  { id: ada, name: 'Ada' },
  { id: grace, name: 'Grace' },
];

const things: Thing[] = [
  { id: words ? 'anvil' : '1', name: 'Anvil', size: 5, status: 'active', owner_id: ada },
  { id: words ? 'bellows' : '2', name: 'Bellows', size: 3, status: 'active', owner_id: ada },
  { id: words ? 'chisel' : '3', name: 'Chisel', size: 1, status: 'active', owner_id: grace },
  { id: words ? 'drill' : '4', name: 'Drill', size: 2, status: 'active', owner_id: null },
  { id: words ? 'ember' : '5', name: 'Ember', size: 4, status: 'active', owner_id: grace },
];
for (let n = 0; n < (Number(process.env['KIT_FIXTURE_FAKE_THINGS'] ?? '0') || 0); n++) {
  things.push({ id: String(10_000 + n), name: `Extra thing ${n}`, size: n, status: 'active', owner_id: null });
}

let nextId = 1000;

const ACCOUNT_FIELD = process.env['KIT_FIXTURE_FAKE_ACCOUNT_FIELD'] || undefined;
const shown = (thing: Thing): Record<string, unknown> => ({
  ...thing,
  ...(process.env['KIT_FIXTURE_FAKE_FAULT'] === 'extra-field' ? { internal_score: 0.5 } : {}),
  ...(ACCOUNT_FIELD === undefined ? {} : { [ACCOUNT_FIELD]: 'x' }),
});

function answer(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify(body));
}

async function bodyOf(req: IncomingMessage): Promise<unknown> {
  const chunks: Buffer[] = [];
  for await (const chunk of req) chunks.push(Buffer.from(chunk));
  const text = Buffer.concat(chunks).toString('utf8');
  return text === '' ? undefined : JSON.parse(text);
}

const server = createServer(async (req, res) => {
  try {
    const url = new URL(req.url ?? '/', 'http://fake.invalid');
    if (req.headers.authorization !== `Bearer ${TOKEN}`) return answer(res, 401, { error: 'not signed in' });
    const path = url.pathname.replace(/\/+$/, '');
    const method = req.method ?? 'GET';

    if (method === 'GET' && path === '/v1/things') {
      const cursor = Number(url.searchParams.get('cursor') ?? '0') || 0;
      const limit = Math.min(Number(url.searchParams.get('limit') ?? PAGE_SIZE) || PAGE_SIZE, PAGE_SIZE);
      const page = things.slice(cursor, cursor + limit);
      const next = cursor + limit < things.length ? String(cursor + limit) : null;
      return answer(res, 200, { data: page.map(shown), next_cursor: next });
    }
    if (method === 'POST' && path === '/v1/things') {
      const key = REPEAT_HEADER === undefined ? undefined : req.headers[REPEAT_HEADER.toLowerCase()];
      const made = typeof key === 'string' ? madeBy.get(key) : undefined;
      if (made !== undefined) return answer(res, 201, { data: shown(made) });
      const body = await bodyOf(req);
      const name: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'name') : undefined;
      const size: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'size') : undefined;
      if (typeof name !== 'string' || name === '') return answer(res, 422, { error: 'name is required' });
      const thing: Thing = { id: String(nextId++), name, size: typeof size === 'number' ? size : 0, status: 'active', owner_id: null };
      things.push(thing);
      if (typeof key === 'string') madeBy.set(key, thing);
      return answer(res, 201, { data: shown(thing) });
    }
    const thing = /^\/v1\/things\/([^/]+)$/.exec(path);
    if (method === 'GET' && thing !== null) {
      const found = things.find((t) => t.id === thing[1]);
      return found === undefined ? answer(res, 404, { error: 'no such thing' }) : answer(res, 200, { data: shown(found) });
    }
    if (method === 'GET' && path === '/v1/people') return answer(res, 200, { data: people });
    const person = /^\/v1\/people\/([^/]+)$/.exec(path);
    if (method === 'GET' && person !== null) {
      const found = people.find((p) => p.id === person[1]);
      return found === undefined ? answer(res, 404, { error: 'no such person' }) : answer(res, 200, { data: found });
    }
    return answer(res, 404, { error: 'no such route' });
  } catch (error) {
    return answer(res, 500, { error: String(error) });
  }
});

server.listen(Number(process.argv[2] ?? 0), '127.0.0.1', () => {
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake has no port');
  console.log(`listening http://127.0.0.1:${address.port}/v1`);
});
