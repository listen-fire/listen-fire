// `@lf/mcp` run as the WebAssembly component it ships (modules/mcp, dist/mcp.wasm), through the built
// listen-fire, against fake MCP servers on loopback: the reference SDK's server (modules/mcp/__test__/fake_server.ts)
// for the answers a server gives as JSON and as an event stream, and a hand written one (scripted_server.ts) for a
// JSON-RPC error, a request from the server and a stream the server keeps open. Each case is read back from the run.
//
// A component reaches an address only over https, unless the install lends it one origin: the fakes are plain http,
// so each project is connected with `--base-url <the fake's origin>`.

import './no_module_process';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf as lfSync } from './example';
import { entryFor, startFakeModulesList } from './fake_modules_list';
import { startFakeRegistry } from './fake_registry';
import { lf } from './interactive';
import { lfBinary } from './lf_bin';
import { ON_A_TERMINAL, SKIP_WITHOUT_PYTHON } from './on_a_terminal';
import { ok, within } from './step_helpers';
import { startFakeMcpServer, type FakeMcpServer } from '../../../../modules/mcp/__test__/fake_server';
import { SCRIPTED_TOKEN, startScriptedMcpServer, type ScriptedMcpServer } from '../../../../modules/mcp/__test__/scripted_server';

const MODULE = resolve(__dirname, '../../../../modules/mcp');
const WASM_PATH = join(MODULE, 'dist/mcp.wasm');
const TOKEN = 'mcp-component-token';

/** The module's own `lf.addressField`, as its package says it; it declares no `lf.reachesAnyHost`. */
function declaredAddressField(): string {
  const parsed: unknown = JSON.parse(readFileSync(join(MODULE, 'package.json'), 'utf8'));
  const lfBlock = typeof parsed === 'object' && parsed !== null ? Reflect.get(parsed, 'lf') : undefined;
  const field = typeof lfBlock === 'object' && lfBlock !== null ? Reflect.get(lfBlock, 'addressField') : undefined;
  const anyHost = typeof lfBlock === 'object' && lfBlock !== null ? Reflect.get(lfBlock, 'reachesAnyHost') : undefined;
  assert.equal(field, 'url', 'modules/mcp/package.json names url as lf.addressField');
  assert.equal(anyHost, undefined, 'modules/mcp/package.json declares no lf.reachesAnyHost');
  return String(field);
}

const closing: Array<() => Promise<void>> = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

/** A project with `@lf/mcp` connected as its component, lent the fake's origin, and one token credential `srv`. */
async function connected(server: { url: string }, token: string): Promise<string> {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/mcp build:component`);
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-mcp-component-')), 'proj');
  assert.equal(lfSync(join(dir, '..'), 'init', 'proj').code, 0);
  const origin = new URL(server.url).origin;
  await ok('connect', lf(dir, ['connect', '@lf/mcp', '--yes', '--base-url', origin]));
  assert.match(readFileSync(join(dir, 'externals/mcp/lf-external.yaml'), 'utf8'), /^component: "@lf\/mcp"$/m, 'connect installs MCP as its component');
  await ok('credential add', lf(dir, ['credential', 'add', '--module', '@lf/mcp', 'srv', '--credential', 'mcp_token'], { answers: [server.url, token, ''] }));
  return dir;
}

async function withFake<T>(options: Parameters<typeof startFakeMcpServer>[0], use: (fake: FakeMcpServer) => Promise<T>): Promise<T> {
  const fake = await startFakeMcpServer(options);
  try {
    return await use(fake);
  } finally {
    await fake.close();
  }
}

async function withScripted<T>(use: (fake: ScriptedMcpServer) => Promise<T>): Promise<T> {
  const fake = await startScriptedMcpServer();
  try {
    return await use(fake);
  } finally {
    await fake.close();
  }
}

/** listen-fire without blocking this process, which serves the fake: a step that never ends fails by name. */
async function run(dir: string, args: string[], waitMs = 60_000): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done, waitMs);
  } catch (e) {
    running.stop();
    throw e;
  }
}

interface Shown {
  status: unknown;
  value: unknown;
  out: string;
}

function at(value: unknown, ...path: string[]): unknown {
  return path.reduce<unknown>((inside, key) => (typeof inside === 'object' && inside !== null ? Reflect.get(inside, key) : undefined), value);
}

/** The run a movement's latest run is, as `listen-fire runs show --json` gives it. */
async function shown(dir: string, movement: string): Promise<Shown> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  const record: unknown = JSON.parse(out);
  return { status: at(record, 'run', 'status'), value: at(record, 'run', 'returned', 'value'), out };
}

function program(name: string, body: string): string {
  return `srv = connect \`@lf/mcp\` using srv

function ${name}(run: <manual-[:Invocations]->>) {
${body}
}

listen to manual-[:Invocations]-> fire ${name}
`;
}

const ISSUES = program(
  'issues',
  `  issue = write srv-[:create_issue]-> { title: "From a program", team: "ENG" }
  found = only(srv-[r:search_issues WHERE r.query == "Login"]->)
  if (found == null) { fail("no issue found") }
  return "\${issue.text} / \${found.count}: \${Text.join(found.titles, ",")}"`,
);

/** The program written into the project, checked. */
async function writeProgram(dir: string, name: string, text: string): Promise<void> {
  writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
  const checked = await run(dir, ['check']);
  assert.equal(checked.code, 0, checked.out);
}

for (const [answered, options] of [
  ['JSON', { kind: 'issues', token: TOKEN }],
  ['an event stream', { kind: 'issues', token: TOKEN, stream: true }],
] as const) {
  test(`MCP as its component: the server's tools type the program, and a write and a read return their answers as ${answered}`, { timeout: 5 * 60_000 }, async () => {
    await withFake(options, async (fake) => {
      const dir = await connected(fake, TOKEN);
      // The catalog is the server's tool list: a tool it lacks is refused, naming the ones it has.
      writeFileSync(join(dir, 'movements/issues.mvt'), ISSUES.replace('write srv-[:create_issue]->', 'write srv-[:create_ticket]->'));
      const refused = await run(dir, ['check']);
      assert.equal(refused.code, 1, refused.out);
      assert.match(refused.out, /MOV_LINKED_UNKNOWN_EDGE 'srv' .* has no edge 'create_ticket' .* it declares: search_issues, create_issue/);

      await writeProgram(dir, 'issues', ISSUES);
      const ran = await run(dir, ['run', 'issues']);
      assert.equal(ran.code, 0, ran.out);
      const issues = await shown(dir, 'issues');
      assert.equal(issues.status, 'completed', issues.out);
      assert.equal(issues.value, 'created ENG-2: From a program / 1: Login page is slow', issues.out);
      assert.deepEqual(fake.calls, [
        { tool: 'create_issue', args: { title: 'From a program', team: 'ENG' } },
        { tool: 'search_issues', args: { query: 'Login' } },
      ]);
      assert.ok(fake.presented.length > 0 && fake.presented.every((p) => p === `Bearer ${TOKEN}`), 'every request carried the credential');
    });
  });
}

test('MCP as its component: a tool the server refuses fails the run with the server’s own text', { timeout: 5 * 60_000 }, async () => {
  await withFake({ kind: 'issues', token: TOKEN }, async (fake) => {
    const dir = await connected(fake, TOKEN);
    await writeProgram(dir, 'refused', program('refused', '  write srv-[:create_issue]-> { title: "fail", team: "ENG" }'));
    const ran = await run(dir, ['run', 'refused']);
    assert.equal(ran.code, 1, ran.out);
    assert.match(ran.out, /create_issue: team ENG does not take issues titled "fail"/);
    const refused = await shown(dir, 'refused');
    assert.equal(refused.status, 'failed', refused.out);
    assert.match(refused.out, /team ENG does not take issues titled \\"fail\\"/);
  });
});

test('MCP as its component: a 429 with Retry-After on a write and a 503 on a read are retried by the host, and the run completes', { timeout: 5 * 60_000 }, async () => {
  await withFake({ kind: 'issues', token: TOKEN }, async (fake) => {
    const dir = await connected(fake, TOKEN);
    await writeProgram(dir, 'issues', ISSUES);
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status: 429, retryAfter: '1' }, { rpc: 'tools/call', tool: 'search_issues', status: 503 });
    const ran = await run(dir, ['run', 'issues']);
    assert.equal(ran.code, 0, ran.out);
    assert.equal(fake.calls.filter((c) => c.tool === 'create_issue').length, 1, 'the write reached the server’s logic once');
    assert.equal(fake.requests.filter((r) => r === 'tools/call:create_issue').length, 2, 'the 429 was answered, then the write was sent again');
    assert.equal(fake.requests.filter((r) => r === 'tools/call:search_issues').length, 2);
  });
});

test('MCP as its component: a JSON-RPC error reaches the run’s record', { timeout: 5 * 60_000 }, async () => {
  await withScripted(async (fake) => {
    const dir = await connected(fake, SCRIPTED_TOKEN);
    await writeProgram(dir, 'rpc_error', program('rpc_error', '  write srv-[:rpc_error]-> { note: "x" }'));
    const ran = await run(dir, ['run', 'rpc_error']);
    assert.equal(ran.code, 1, ran.out);
    assert.match(ran.out, /MCP error -32602: bad arguments from rpc_error/);
    const failed = await shown(dir, 'rpc_error');
    assert.equal(failed.status, 'failed', failed.out);
    assert.match(failed.out, /bad arguments from rpc_error/);
    assert.equal(fake.requests.filter((r) => r === 'tools/call:rpc_error').length, 1, 'a write the server answered is not sent again');
  });
});

test('MCP as its component: a credential the server refuses (401) fails by name', { timeout: 5 * 60_000 }, async () => {
  await withFake({ kind: 'issues', token: TOKEN }, async (fake) => {
    const dir = await connected(fake, 'a-token-the-server-does-not-know');
    writeFileSync(join(dir, 'movements/issues.mvt'), ISSUES);
    const checked = await run(dir, ['check']);
    assert.equal(checked.code, 1, checked.out);
    assert.match(checked.out, new RegExp(`MCP server ${new URL(fake.url).origin.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')} refused the credential \\(HTTP 401\\)`));
    assert.deepEqual(fake.calls, [], 'no tool was called');
  });
});

test('MCP as its component: a request from the server to the client fails the call by name', { timeout: 5 * 60_000 }, async () => {
  await withScripted(async (fake) => {
    const dir = await connected(fake, SCRIPTED_TOKEN);
    await writeProgram(dir, 'asks', program('asks', '  write srv-[:asks_client]-> { note: "x" }'));
    const ran = await run(dir, ['run', 'asks']);
    assert.equal(ran.code, 1, ran.out);
    assert.match(ran.out, /asked this client for sampling\/createMessage/);
    const failed = await shown(dir, 'asks');
    assert.equal(failed.status, 'failed', failed.out);
  });
});

test('MCP as its component: a server that keeps its stream open after the result ends the call by the time limit, naming it', { timeout: 5 * 60_000 }, async () => {
  await withScripted(async (fake) => {
    const dir = await connected(fake, SCRIPTED_TOKEN);
    await writeProgram(dir, 'holds', program('holds', '  write srv-[:holds_open]-> { note: "x" }'));
    const started = Date.now();
    const ran = await run(dir, ['run', 'holds'], 150_000);
    const seconds = (Date.now() - started) / 1000;
    console.log(`the stream kept open: the run ended after ${seconds.toFixed(1)} s:\n${ran.out.trim()}`);
    assert.equal(ran.code, 1, ran.out);
    assert.match(ran.out, /did not answer tools\/call within 60000 ms/);
    assert.match(ran.out, /end the stream after the result/);
    assert.ok(seconds >= 55 && seconds < 120, `ended by the 60 s limit, not before or long after it: ${seconds} s`);
    assert.equal(fake.requests.filter((r) => r === 'tools/call:holds_open').length, 1, 'a write is not sent again');
  });
});

test('listen-fire add shows that MCP reaches the address in its url field, and no other host, before anything is fetched', { skip: SKIP_WITHOUT_PYTHON }, async () => {
  const field = declaredAddressField();
  const list = await startFakeModulesList();
  const registry = await startFakeRegistry();
  closing.push(() => list.close(), () => registry.close());
  const parent = mkdtempSync(join(tmpdir(), 'lf-mcp-add-'));
  assert.equal(lfSync(parent, 'init', 'proj').code, 0);
  const dir = join(parent, 'proj');
  list.put('@lf/mcp', entryFor(registry, '@lf/mcp', []));
  const digest = registry.push('listen-fire/modules/mcp', '1.0.0', {
    manifest: { name: '@lf/mcp', version: '1.0.0', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], addressField: field },
    wasm: Buffer.from('\0asm mcp component bytes'),
  });
  list.listVersion('@lf/mcp', '1.0.0', digest);
  const child = spawn('python3', ['-c', ON_A_TERMINAL, lfBinary(), 'add', '@lf/mcp', '--dir', dir], { env: { ...process.env, LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') } });
  let out = '';
  child.stdout.on('data', (c) => (out += c));
  child.stderr.on('data', (c) => (out += c));
  child.stdin.end('n\n');
  const code = await new Promise<number>((done) => child.on('close', (c) => done(c ?? -1)));
  assert.equal(code, 1, out);
  const lines = out.split(/\r?\n/);
  assert.ok(lines.includes(`It may also send requests to the address you give in its credential field "${field}", over that address's own scheme and port, in the calls made with that credential, and to an address you give at listen-fire connect --base-url.`), out);
  assert.ok(!out.includes('any host'), out);
  assert.match(out, /Nothing was added\./);
  assert.ok(!registry.requests.some((r) => r.path.includes('/blobs/')), 'no file was fetched');
});
