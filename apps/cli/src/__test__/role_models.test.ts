// An installed module that fills the models role, through the real binary: models=@lf/anthropic
// (role-modules/models-anthropic, built before the tests and never by them) added from a fake
// registry, named by lf.yaml's `core: { models: "@lf/anthropic" }`, connected with a key and an
// operator's base URL that points it at a fake Messages API on loopback, and asked by a run's
// extraction. No request reaches a vendor.

import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingHttpHeaders } from 'node:http';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, test } from 'node:test';
import { z } from 'zod';

import { companies } from './example';
import { lf } from './interactive';
import { roleModuleProject, type RoleModuleProject } from './role_module';

const ANSWER = 'Vireo Robotics, welcomed by an installed module';

/** An extraction's reply as the model writes it: the one record's `Line`, with the content item and
 *  the words of it the value rests on. */
function extractionReply(line: string): string {
  return JSON.stringify({ record: { Line: { value: line, evidence: { item: 0, quote: 'Vireo Robotics' } } } });
}
/** Not a real key: what a leak would show, wherever it went. */
const KEY = 'sk-ant-test-key-not-real-e6';
const MODELS_ANTHROPIC = join(resolve(__dirname, '../../../..'), 'role-modules/models-anthropic');
const Package = z.object({ lf: z.object({ name: z.string(), role: z.string(), reaches: z.array(z.string()) }) });

const opened: Array<{ close(): Promise<void> | void }> = [];
after(async () => {
  await Promise.all(opened.map((o) => o.close()));
});

interface Received {
  headers: IncomingHttpHeaders;
  body: unknown;
}

/** A Messages API that streams `text` to every request, 120 tokens in (100 of them read from the
 *  cache) and 8 out. */
async function fakeMessagesApi(text = extractionReply(ANSWER)): Promise<{ url: string; received: Received[]; close(): void }> {
  const received: Received[] = [];
  const events: Array<[string, object]> = [
    ['message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 20, cache_read_input_tokens: 100, output_tokens: 0 } } }],
    ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
    ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text } }],
    ['content_block_stop', { type: 'content_block_stop', index: 0 }],
    ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: 8 } }],
    ['message_stop', { type: 'message_stop' }],
  ];
  const server = createServer((request, response) => {
    let raw = '';
    request.on('data', (chunk: Buffer) => (raw += chunk.toString()));
    request.on('end', () => {
      received.push({ headers: request.headers, body: JSON.parse(raw) });
      response.writeHead(200, { 'content-type': 'text/event-stream' });
      response.end(events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object', 'the fake listens on a port');
  const made = { url: `http://127.0.0.1:${address.port}`, received, close: () => void server.close() };
  opened.push(made);
  return made;
}

/** The project, models=@lf/anthropic added with its package's `lf` as its manifest (its hosts
 *  replaced by `lent`'s) and connected with `settings` (none: added, not connected). */
async function anthropicProject(settings?: Record<string, string>, lent?: { reaches: string[] }): Promise<RoleModuleProject> {
  const wasm = join(MODELS_ANTHROPIC, 'dist/models-anthropic.wasm');
  assert.ok(existsSync(wasm), `${wasm} is not built: run `corepack pnpm build:component` in role-modules/models-anthropic`);
  const { lf: declared } = Package.parse(JSON.parse(readFileSync(join(MODELS_ANTHROPIC, 'package.json'), 'utf8')));
  const manifest = { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: lent?.reaches ?? declared.reaches, role: declared.role, capabilities: [] };
  const made = await roleModuleProject({ wasm, written: `${declared.role}=${declared.name}`, manifest, settings, listed: declared.reaches });
  opened.push(made);
  return made;
}

const EXTRACTING = [
  'import { acme_crm } from adapters',
  'import { acme } from credentials',
  '',
  'crm = connect acme_crm using acme',
  '',
  'node Welcome: "a welcome for a company" {',
  '  Line: <text> "one friendly line welcoming the company, by name"',
  '}',
  '',
  'function name_it(company: <crm-[:Company]->>) {',
  '  write crm-[:Company]-> { Name: extractOne([company.Name], Welcome)?.Line ?? "unnamed" }',
  '}',
  '',
  'listen to crm-[:Company]-> fire name_it',
  '',
].join('\n');

/** Every file under `dir` but the secrets file, read whole: where a leaked key would rest. */
function everythingKept(dir: string): string {
  const read = (at: string): string[] =>
    readdirSync(at).flatMap((name) => {
      const path = join(at, name);
      if (name === 'secrets.yaml' || name === 'node_modules' || name === '.cache') return [];
      return statSync(path).isDirectory() ? read(path) : [readFileSync(path).toString('latin1')];
    });
  return read(dir).join('\n');
}

test('a run asks the installed models module, which reaches the operator base URL with its key; the answer, its cost and its cache breakpoints arrive, and the key is nowhere else', async () => {
  const fake = await fakeMessagesApi();
  const at = await anthropicProject({ api_key: KEY, base_url_override: fake.url });
  writeFileSync(join(at.dir, 'movements/named.mvt'), EXTRACTING);
  const run = await at.run('run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.equal(fake.received.length, 1, run.out);
  const [request] = fake.received;
  assert.equal(request?.headers['x-api-key'], KEY);
  assert.match(JSON.stringify(request?.body), /Vireo Robotics/);
  assert.match(JSON.stringify(request?.body), /"cache_control":\{"type":"ephemeral"/, 'the call carries its cache breakpoints to the vendor');
  assert.ok(companies(at.dir).includes(ANSWER), `${companies(at.dir).join(', ')}\n${run.out}`);
  const db = new DatabaseSync(join(at.dir, '.lf', 'state.db'));
  try {
    const spent = z.array(z.object({ spent: z.number() })).parse(db.prepare('select spent_microdollars as spent from run').all()).map((r) => r.spent).sort((a, b) => a - b);
    assert.equal(spent.length, 2, 'the example movement runs too, and calls no model');
    assert.equal(spent[0], 0);
    assert.ok((spent[1] ?? 0) > 0, `the call is charged at the module's prices: ${spent.join(', ')}`);
  } finally {
    db.close();
  }
  const shown = await at.run('runs', 'show', '--last');
  assert.ok(!run.out.includes(KEY) && !shown.out.includes(KEY), 'the key is in no output');
  assert.ok(!everythingKept(at.dir).includes(KEY), 'the key is in no run record or log, only its secrets entry');
});

test('check loads the installed models module and asks nothing of its vendor', async () => {
  const fake = await fakeMessagesApi();
  const at = await anthropicProject({ api_key: KEY, base_url_override: fake.url });
  const checked = await at.run('check');
  assert.equal(checked.code, 0, checked.out);
  assert.equal(fake.received.length, 0, checked.out);
});

// `add` refuses such a module, so the lock and the module's manifest are edited by hand, as an operator could.
test('check refuses a models module whose lock declares the capability models, as a run refuses it', async () => {
  const at = await anthropicProject({ api_key: KEY });
  const lockFile = join(at.dir, 'lf.lock');
  const Lock = z.object({ modules: z.record(z.string(), z.object({ manifest: z.record(z.string(), z.unknown()) }).passthrough()) }).passthrough();
  const lock = Lock.parse(JSON.parse(readFileSync(lockFile, 'utf8')));
  const entry = lock.modules['models=@lf/anthropic'];
  assert.ok(entry !== undefined, readFileSync(lockFile, 'utf8'));
  entry.manifest = { ...entry.manifest, capabilities: ['models'] };
  writeFileSync(lockFile, JSON.stringify(lock, null, 2));
  writeFileSync(join(at.dir, 'lf-modules/models=@lf/anthropic/lf-module.json'), JSON.stringify(entry.manifest));
  const checked = await at.run('check');
  assert.equal(checked.code, 1, checked.out);
  assert.match(checked.out, /models=@lf\/anthropic declares the capability models, which listen-fire does not lend to a module that fills the models role: it would ask itself\. \(MODULE_CAPABILITY_NOT_LENT\)/);
});

test('a key of spaces alone is no key: check says the module has no value for it', async () => {
  const at = await anthropicProject();
  writeFileSync(join(at.dir, 'movements/named.mvt'), EXTRACTING);
  const spaces = { LF_SECRET__MODELS_ANTHROPIC__MODULE: 'models=@lf/anthropic', LF_SECRET__MODELS_ANTHROPIC__API_KEY: '   ' };
  const checked = await lf(at.dir, ['check'], { env: { ...at.env, ...spaces } }).done;
  assert.equal(checked.code, 1, checked.out);
  assert.match(checked.out, /has no value for its setting api_key/);
});

test('check warns when two secrets entries name the models module, naming the one a run reads', async () => {
  const at = await anthropicProject({ api_key: KEY });
  const checked = await lf(at.dir, ['check'], { env: { ...at.env, LF_SECRET__SPARE__MODULE: 'models=@lf/anthropic', LF_SECRET__SPARE__API_KEY: 'another' } }).done;
  assert.equal(checked.code, 0, checked.out);
  assert.match(checked.out, /warning: the secrets entries "\w+" and "\w+" both name models=@lf\/anthropic: listen-fire reads "\w+" and not "\w+"; remove the one you do not mean \(SECRETS_ENTRY_UNREAD\)/);
  assert.ok(checked.out.includes('"spare"') && checked.out.includes('"models_anthropic"'), checked.out);
});

test('check --json carries the same warning as a diagnostic of severity warning, which does not fail the check', async () => {
  const at = await anthropicProject({ api_key: KEY });
  const checked = await lf(at.dir, ['check', '--json'], { env: { ...at.env, LF_SECRET__SPARE__MODULE: 'models=@lf/anthropic', LF_SECRET__SPARE__API_KEY: 'another' } }).done;
  assert.equal(checked.code, 0, checked.out);
  const Doc = z.object({ ok: z.boolean(), errors: z.number(), diagnostics: z.array(z.object({ code: z.string(), severity: z.string(), message: z.string() })) });
  const doc = Doc.parse(JSON.parse(checked.out));
  assert.equal(doc.ok, true);
  assert.equal(doc.errors, 0);
  const warned = doc.diagnostics.filter((d) => d.code === 'SECRETS_ENTRY_UNREAD');
  assert.equal(warned.length, 1, checked.out);
  assert.equal(warned[0]?.severity, 'warning');
  assert.match(warned[0]?.message ?? '', /the secrets entries "models_anthropic" and "spare" both name models=@lf\/anthropic: listen-fire reads "models_anthropic" and not "spare"/);
});

test('a module asked to reach a host it was not lent fails the run naming the host, and sends nothing', async () => {
  // Added with no hosts lent and no override, so the module's own default, the vendor's address, is
  // refused before anything is sent: no request leaves the machine.
  const at = await anthropicProject({ api_key: KEY }, { reaches: [] });
  writeFileSync(join(at.dir, 'movements/named.mvt'), EXTRACTING);
  const denied = await at.run('run', '--event', 'events/company_created.json');
  assert.match(denied.out, /the host did not let this module reach api\.anthropic\.com \(the Anthropic API\)/);
  assert.ok(!denied.out.includes(KEY), denied.out);
});
