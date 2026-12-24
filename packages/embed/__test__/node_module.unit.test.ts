// A Node product starts a module that `listen-fire add` placed as a Node program (a lock entry with `node:`), as the
// tool starts one: the folder is checked against lf.lock and npm's record of what it placed, the install entry the
// package ships is read, and the process is run with a token of its own. The package's start file runs the example
// project's fake CRM, so a program writes through it over the wire. Every test stops what it started.

import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync, existsSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import { tmpdir } from 'node:os';
import { createHash } from 'node:crypto';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { BUDGET_SPENT_MESSAGE } from 'engine-contracts';
import type { ModuleLog } from 'module-kit';

import { budgetRefusal, createEmbeddedHost, loadInstalledModules, modelsRefusal, nodeModulesIn, startInstalledNodeModule, startedModuleOf, type NodeModuleStart, type StartedNodeModule } from '..';

jest.setTimeout(60_000);

const CRM = resolve(__dirname, '../../../examples/lf-acme/externals/acme_crm/server.mjs');
const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const PACKAGE = '@acme/crm-module';
const INTEGRITY = `sha512-${Buffer.alloc(64, 7).toString('base64')}`;
const START = `node_modules/${PACKAGE}/dist/serve.js`;

const made: string[] = [];
const started: StartedNodeModule[] = [];
const servers: Server[] = [];
afterEach(async () => {
  await Promise.all(started.splice(0).map((module) => module.stop()));
  await Promise.all(servers.splice(0).map((server) => new Promise((done) => server.close(done))));
});
afterAll(() => {
  for (const dir of made) rmSync(dir, { recursive: true, force: true });
});

function freshFolder(): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-embed-node-module-'));
  made.push(dir);
  return dir;
}

/** The start file: it notes its pid beside the project, then runs the fake CRM in this process. */
const crmStart = (pidFile: string): string => `require('node:fs').writeFileSync(${JSON.stringify(pidFile)}, String(process.pid));
import(${JSON.stringify(pathToFileURL(CRM).href)});
`;

/** The start file: it notes each pid it runs as and each start, then runs the fake CRM in this process; the CRM
 *  declares no poll or webhook of its own, so what the manifest it answers gains is `declared`, with `listed`
 *  among its methods. */
const crmStartDeclaring = (input: { pids: string; declared?: Record<string, unknown>; listed?: string[] }): string => `const http = require('node:http'); const fs = require('node:fs');
fs.appendFileSync(${JSON.stringify(input.pids)}, process.pid + '\\n');
const serve = http.createServer;
http.createServer = (handler) => serve((req, res) => {
  let body = '';
  req.on('data', (chunk) => (body += chunk));
  const end = res.end.bind(res);
  res.end = (chunk) => {
    if (JSON.parse(body).method !== 'manifest') return end(chunk);
    const answer = JSON.parse(chunk);
    Object.assign(answer.result, ${JSON.stringify(input.declared ?? {})});
    answer.result.methods.push(...${JSON.stringify(input.listed ?? [])});
    return end(JSON.stringify(answer));
  };
  handler(req, res);
});
require('node:module').syncBuiltinESMExports();
import(${JSON.stringify(pathToFileURL(CRM).href)});
`;

/** An adapter install entry that runs the start file, is sent the connection's `token` as its bearer (as the tool's
 *  test entry is), keeps the CRM's state at `state`, with `more` lines after it. */
const crmEntry = (state: string, more = ''): string =>
  `name: crm\nkind: adapter\ncommand: [node, ${START}]\nauth: { kind: bearer, field: token }\nenv:\n  ACME_CRM_STATE: ${JSON.stringify(state)}\n${more}`;

interface Placed {
  project: string;
  /** A file the start file may note things in, beside the project. */
  scratch: string;
}

/** What `listen-fire add` places for one Node module: its entry in lf.lock, its package with the install entry and
 *  start file, and npm's record of the tree. `project` adds the module to a folder made earlier. */
function nodeProject(input: { installEntry: string; startFile: string; name?: string; project?: Placed; engines?: string }): Placed {
  const placed = input.project ?? { project: freshFolder(), scratch: freshFolder() };
  const name = input.name ?? '@acme/crm';
  const lockPath = join(placed.project, 'lf.lock');
  const lock = existsSync(lockPath) ? JSON.parse(readFileSync(lockPath, 'utf8')) : { lockVersion: 2, modules: {} };
  lock.modules[name] = { listed: true, node: { engines: input.engines ?? '>=24.20.0 <25', integrity: INTEGRITY, package: PACKAGE, start: 'lf-external.yaml' }, range: '1', version: '1.0.0' };
  writeFileSync(lockPath, JSON.stringify(lock));
  const folder = join(placed.project, 'lf-modules', name);
  const packageFolder = join(folder, 'node_modules', PACKAGE);
  mkdirSync(join(packageFolder, 'dist'), { recursive: true });
  writeFileSync(join(packageFolder, 'package.json'), JSON.stringify({ name: PACKAGE, version: '1.0.0' }));
  writeFileSync(join(packageFolder, 'lf-external.yaml'), input.installEntry);
  writeFileSync(join(packageFolder, 'dist/serve.js'), input.startFile);
  writeFileSync(join(folder, 'node_modules/.package-lock.json'), JSON.stringify({ packages: { [`node_modules/${PACKAGE}`]: { version: '1.0.0', integrity: INTEGRITY } } }));
  return placed;
}

async function start(input: NodeModuleStart): Promise<StartedNodeModule> {
  const module = await startInstalledNodeModule(input);
  started.push(module);
  return module;
}

function gone(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return false;
  } catch {
    return true;
  }
}

const pidIn = (file: string): number => Number(readFileSync(file, 'utf8'));
const stateIn = (file: string): unknown => JSON.parse(readFileSync(file, 'utf8'));

const MAKE = (adapter: string) => `import { north } from credentials

crm = connect \`${adapter}\` using north

function make(run: <manual-[:Invocations]->>) {
  write crm-[:Company]-> { Name: "Acme" }
}

listen to manual-[:Invocations]-> fire make
`;

/** One run of MAKE against `module`, in a host of its own, for tenant acme; `settings` are the connection's, given as
 *  a product gives a connection's settings to every module (`moduleHost`'s `constructionArgs`). */
async function runMake(module: StartedNodeModule, limits: { costCapMicrodollars?: number } = {}, settings?: Readonly<Record<string, string>>) {
  const host = createEmbeddedHost({ modules: [module.module], moduleHost: () => ({ log: SILENT, ...(settings !== undefined ? { constructionArgs: settings } : {}) }), limits });
  await host.connect('acme', { name: 'north', module: module.module.module, credential: { token: 'dev-token' } });
  expect(await host.save('acme', { name: 'make', source: MAKE(module.module.package) })).toEqual({ saved: true, listens: 1 });
  const [ran, ...more] = await host.run('acme', { program: 'make' });
  expect(more).toEqual([]);
  return ran?.outcome;
}

test('an installed Node adapter starts, and a program writes through it', async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const state = join(at.scratch, 'crm.json');
  const pidFile = join(at.scratch, 'pid');
  nodeProject({ project: at, installEntry: crmEntry(state), startFile: crmStart(pidFile) });
  const crm = await start({ project: at.project, name: '@acme/crm' });
  expect(crm.module.package).toBe('@acme/crm');
  expect(await runMake(crm)).toMatchObject({ ok: true, parked: false });
  expect(stateIn(state)).toMatchObject({ companies: [{ fields: { Name: 'Acme' } }] });
  const pid = pidIn(pidFile);
  expect(gone(pid)).toBe(false);
  await crm.stop();
  expect(gone(pid)).toBe(true);
});

/** A loopback door that answers the models door as a product would: by who holds the token, by what it declared, and
 *  by the budget the ask carries. */
async function productDoor(): Promise<string> {
  const server = createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      const answer = (status: number, json: unknown) => {
        res.writeHead(status, { 'content-type': 'application/json' });
        res.end(JSON.stringify(json));
      };
      if (!/^\/api\/public\/adapter\/[^/]+\/models$/.test(req.url ?? '')) return answer(404, { error: 'not_found' });
      const holder = startedModuleOf(req.headers.authorization ?? '');
      if (holder === undefined) return answer(401, { error: 'unauthorized' });
      const refused = modelsRefusal(holder);
      if (refused !== undefined) return answer(403, { error: 'capability_not_lent', message: refused });
      const spent = budgetRefusal(JSON.parse(body));
      if (spent !== undefined) return answer(200, spent);
      return answer(200, { text: 'named', cost: [] });
    });
  });
  servers.push(server);
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the door listens on no port');
  return `http://127.0.0.1:${address.port}`;
}

test("the product's door answers only a module that declares models", async () => {
  const hostUrl = await productDoor();
  const at = nodeProject({ installEntry: '', startFile: '' });
  const stateA = join(at.scratch, 'a.json');
  const stateB = join(at.scratch, 'b.json');
  const asking = (name: string) => `  ACME_CRM_ASK_MODEL: "1"\n  ACME_CRM_NAME: ${name}\n`;
  nodeProject({ project: at, installEntry: `${crmEntry(stateA, asking('crm_a'))}capabilities: [models]\n`, startFile: crmStart(join(at.scratch, 'a.pid')) });
  nodeProject({ project: at, name: '@acme/crm-b', installEntry: crmEntry(stateB, asking('crm_b')), startFile: crmStart(join(at.scratch, 'b.pid')) });
  const [declaring, undeclaring] = await Promise.all([start({ project: at.project, name: '@acme/crm', hostUrl }), start({ project: at.project, name: '@acme/crm-b', hostUrl })]);
  await runMake(declaring);
  await runMake(undeclaring);
  expect(stateIn(stateA)).toMatchObject({ asked: [{ status: 200, body: { text: 'named', cost: [] } }] });
  expect(stateIn(stateB)).toMatchObject({ asked: [
    { status: 403, body: { error: 'capability_not_lent', message: '@acme/crm-b asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)' } },
  ] });
  expect(startedModuleOf('Bearer 00')).toBeUndefined();
});

test("a run's budget rides the call to the process, and an ask past it is refused at the product's door", async () => {
  const hostUrl = await productDoor();
  const at = nodeProject({ installEntry: '', startFile: '' });
  const state = join(at.scratch, 'crm.json');
  nodeProject({ project: at, installEntry: `${crmEntry(state, '  ACME_CRM_ASK_MODEL: "1"\n')}capabilities: [models]\n`, startFile: crmStart(join(at.scratch, 'pid')) });
  const crm = await start({ project: at.project, name: '@acme/crm', hostUrl });
  const outcome = await runMake(crm, { costCapMicrodollars: 0 });
  expect(stateIn(state)).toMatchObject({ asked: [{ status: 200, body: { error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE }, cost: [] } }], companies: [] });
  expect(outcome).toMatchObject({ ok: true, parked: true });
});

describe("a connection's settings reach the module on every call, as listen-fire sends them", () => {
  const DECLARED = JSON.stringify([{ name: 'refused_write_wait_seconds' }, { name: 'region', optional: true }]);
  const declaring = async () => {
    const at = nodeProject({ installEntry: '', startFile: '' });
    const state = join(at.scratch, 'crm.json');
    nodeProject({ project: at, installEntry: crmEntry(state, `  ACME_CRM_SETTINGS: ${JSON.stringify(DECLARED)}\n`), startFile: crmStart(join(at.scratch, 'pid')) });
    return { crm: await start({ project: at.project, name: '@acme/crm' }), state };
  };

  test('a setting the module declares is sent with the write', async () => {
    const { crm, state } = await declaring();
    expect(await runMake(crm, {}, { refused_write_wait_seconds: '0' })).toMatchObject({ ok: true, parked: false });
    expect(stateIn(state)).toMatchObject({ settingsSent: [{ refused_write_wait_seconds: '0' }] });
  });

  test('a setting the module does not declare is refused, naming the ones it has', async () => {
    const { crm, state } = await declaring();
    await expect(runMake(crm, {}, { refused_write_wait_seconds: '0', colour: 'red' })).rejects.toThrow(
      'setting colour: @acme/crm has no such setting (it has: refused_write_wait_seconds, region)',
    );
    // The CRM keeps no state until it is written to.
    expect(existsSync(state)).toBe(false);
  });

  test('a setting the module needs and the connection does not give is refused', async () => {
    const { crm } = await declaring();
    await expect(runMake(crm, {}, { region: 'eu' })).rejects.toThrow('@acme/crm needs the setting refused_write_wait_seconds');
  });

  test('a setting that is not text is refused', async () => {
    const { crm } = await declaring();
    await expect(runMake(crm, {}, JSON.parse('{ "refused_write_wait_seconds": 0 }'))).rejects.toThrow('setting refused_write_wait_seconds: expected text, got number');
  });
});

/** Resolves once `check` holds, looked at every 20 ms for at most 5 s. */
async function until(check: () => boolean): Promise<void> {
  for (let waited = 0; !check(); waited += 20) {
    if (waited > 5000) throw new Error('waited 5 s for a process to end');
    await new Promise((done) => setTimeout(done, 20));
  }
}

describe('a process that ends on its own is started again at the next call, as listen-fire starts it', () => {
  test('killed between two calls: the next call goes to a new process with a new token, never to the old one', async () => {
    const hostUrl = await productDoor();
    const at = nodeProject({ installEntry: '', startFile: '' });
    const state = join(at.scratch, 'crm.json');
    const pidFile = join(at.scratch, 'pid');
    nodeProject({ project: at, installEntry: crmEntry(state, '  ACME_CRM_PROBE_DOORS: "1"\n'), startFile: crmStart(pidFile) });
    const crm = await start({ project: at.project, name: '@acme/crm', hostUrl });
    expect(await runMake(crm)).toMatchObject({ ok: true });
    const first = pidIn(pidFile);
    process.kill(first, 'SIGKILL');
    await until(() => gone(first));
    expect(await runMake(crm)).toMatchObject({ ok: true });
    const second = pidIn(pidFile);
    expect(second).not.toBe(first);
    const probed = stateIn(state);
    expect(probed).toMatchObject({ probed: [{ pid: first }, { pid: second }], companies: [{}, {}] });
    const tokens = JSON.parse(readFileSync(state, 'utf8')).probed.map((each: { token: string }) => each.token);
    expect(tokens[1]).not.toBe(tokens[0]);
    expect(startedModuleOf(`Bearer ${tokens[0]}`)).toBeUndefined();
    expect(startedModuleOf(`Bearer ${tokens[1]}`)).toEqual({ name: '@acme/crm', capabilities: [] });
    await crm.stop();
    expect(gone(second)).toBe(true);
    expect(startedModuleOf(`Bearer ${tokens[1]}`)).toBeUndefined();
  });

  test("killed during a call: that call fails in listen-fire's words, and the next is sent to a new process", async () => {
    let askArrived: () => void = () => {};
    const asked = new Promise<void>((done) => (askArrived = done));
    // A models door that never answers its first ask, so that write is in flight while it waits, and names every later one.
    let asks = 0;
    const server = createServer((req, res) => {
      asks += 1;
      if (asks === 1) return askArrived();
      req.resume();
      req.on('end', () => {
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ text: 'named', cost: [] }));
      });
    });
    servers.push(server);
    await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
    const address = server.address();
    if (address === null || typeof address === 'string') throw new Error('the door listens on no port');
    const at = nodeProject({ installEntry: '', startFile: '' });
    const state = join(at.scratch, 'crm.json');
    const pidFile = join(at.scratch, 'pid');
    nodeProject({ project: at, installEntry: `${crmEntry(state, '  ACME_CRM_ASK_MODEL: "1"\n')}capabilities: [models]\n`, startFile: crmStart(pidFile) });
    const crm = await start({ project: at.project, name: '@acme/crm', hostUrl: `http://127.0.0.1:${address.port}` });
    const running = runMake(crm);
    await asked;
    const first = pidIn(pidFile);
    process.kill(first, 'SIGKILL');
    expect(JSON.stringify(await running)).toContain('could not be reached for method \\"createRecord\\"');
    await until(() => gone(first));
    expect(await runMake(crm)).toMatchObject({ ok: true });
    expect(pidIn(pidFile)).not.toBe(first);
    server.closeAllConnections();
  });

  test('a module that dies at every start is started once per call, and each call is refused with its end', async () => {
    const at = nodeProject({ installEntry: '', startFile: '' });
    const pidFile = join(at.scratch, 'pid');
    const dying = join(at.scratch, 'dying');
    const starts = join(at.scratch, 'starts');
    const startFile = `const fs = require('node:fs'); fs.appendFileSync(${JSON.stringify(starts)}, 'start\\n');
if (fs.existsSync(${JSON.stringify(dying)})) { process.stderr.write('dying\\n'); process.exit(1); }
${crmStart(pidFile)}`;
    nodeProject({ project: at, installEntry: crmEntry(join(at.scratch, 'crm.json')), startFile });
    const crm = await start({ project: at.project, name: '@acme/crm' });
    expect(await runMake(crm)).toMatchObject({ ok: true });
    writeFileSync(dying, '');
    const first = pidIn(pidFile);
    process.kill(first, 'SIGKILL');
    await until(() => gone(first));
    const refusal = '@acme/crm 1.0.0 ended with code 1 before it said where it listens: dying (NODE_MODULE_START_FAILED)';
    expect(JSON.stringify(await runMake(crm).catch((error: Error) => error.message))).toContain(refusal);
    expect(JSON.stringify(await runMake(crm).catch((error: Error) => error.message))).toContain(refusal);
    expect(readFileSync(starts, 'utf8')).toBe('start\nstart\nstart\n');
    await crm.stop();
  });

  test('after stop() a call is refused, and nothing is started', async () => {
    const at = nodeProject({ installEntry: '', startFile: '' });
    const pidFile = join(at.scratch, 'pid');
    nodeProject({ project: at, installEntry: crmEntry(join(at.scratch, 'crm.json')), startFile: crmStart(pidFile) });
    const crm = await start({ project: at.project, name: '@acme/crm' });
    await crm.stop();
    expect(JSON.stringify(await runMake(crm).catch((error: Error) => error.message))).toContain('@acme/crm was stopped (its stop() was called)');
    expect(gone(pidIn(pidFile))).toBe(true);
  });
});

test("the product's door refuses an ask past the budget it carries", () => {
  expect(budgetRefusal({ label: 'acme.name', system: 'Name it', userMessage: 'x', budget: { remainingMicrodollars: 0 } })).toEqual({
    error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE },
    cost: [],
  });
  expect(budgetRefusal({ label: 'acme.name', system: 'Name it', userMessage: 'x', budget: { remainingMicrodollars: 1 } })).toBeUndefined();
  expect(budgetRefusal({ label: 'acme.name', system: 'Name it', userMessage: 'x' })).toBeUndefined();
});

test('an install entry that names a role is refused before it starts', async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const ran = join(at.scratch, 'ran');
  nodeProject({ project: at, installEntry: `name: crm\nkind: core\nslot: ocr\ncommand: [node, ${START}]\n`, startFile: `require('node:fs').writeFileSync(${JSON.stringify(ran)}, 'ran');` });
  await expect(start({ project: at.project, name: '@acme/crm' })).rejects.toMatchObject({
    code: 'NODE_MODULE_ROLE_DIFFERS',
    message: `lf-modules/@acme/crm/node_modules/${PACKAGE}/lf-external.yaml says it fills the ocr role, and lf.lock holds @acme/crm as an adapter or a plugin. It was not started. (NODE_MODULE_ROLE_DIFFERS)`,
  });
  expect(existsSync(ran)).toBe(false);
});

test('a process that ends before it listens is refused with its code and its last lines', async () => {
  const at = nodeProject({ installEntry: `name: crm\nkind: adapter\ncommand: [node, ${START}]\n`, startFile: "process.stderr.write('one\\ntwo\\nthree\\nfour\\nfive\\nboom\\n'); process.exit(3);" });
  await expect(start({ project: at.project, name: '@acme/crm' })).rejects.toMatchObject({
    code: 'NODE_MODULE_START_FAILED',
    message: '@acme/crm 1.0.0 ended with code 3 before it said where it listens: two\nthree\nfour\nfive\nboom (NODE_MODULE_START_FAILED)',
  });
});

test('a process that never listens is stopped at the time limit', async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const pidFile = join(at.scratch, 'pid');
  nodeProject({ project: at, installEntry: `name: crm\nkind: adapter\ncommand: [node, ${START}]\n`, startFile: `require('node:fs').writeFileSync(${JSON.stringify(pidFile)}, String(process.pid)); setInterval(() => {}, 1000);` });
  await expect(start({ project: at.project, name: '@acme/crm', startTimeoutMs: 500 })).rejects.toMatchObject({
    code: 'NODE_MODULE_START_FAILED',
    message: '@acme/crm 1.0.0 did not say where it listens within 500 ms, and was stopped (NODE_MODULE_START_FAILED)',
  });
  expect(gone(pidIn(pidFile))).toBe(true);
});

describe('what a start checks before anything runs, refused with the tool\'s codes', () => {
  const ADAPTER = `name: crm\nkind: adapter\ncommand: [node, ${START}]\n`;
  const refusedWith = async (code: string, input: { installEntry?: string; engines?: string; change?: (at: Placed) => void }, text?: string) => {
    const at = nodeProject({ installEntry: '', startFile: '' });
    const ran = join(at.scratch, 'ran');
    nodeProject({ project: at, installEntry: input.installEntry ?? ADAPTER, startFile: `require('node:fs').writeFileSync(${JSON.stringify(ran)}, 'ran');`, ...(input.engines !== undefined ? { engines: input.engines } : {}) });
    input.change?.(at);
    const refused = start({ project: at.project, name: '@acme/crm' });
    await expect(refused).rejects.toMatchObject({ code });
    if (text !== undefined) await expect(refused).rejects.toMatchObject({ message: `${text} (${code})` });
    expect(existsSync(ran)).toBe(false);
  };

  test('a module lf.lock does not hold', async () => {
    const at = nodeProject({ installEntry: ADAPTER, startFile: '' });
    await expect(start({ project: at.project, name: '@acme/other' })).rejects.toMatchObject({ code: 'MODULE_NOT_INSTALLED' });
  });

  test("npm's record of another integrity", () =>
    refusedWith('NODE_MODULE_NOT_INSTALLED_HERE', {
      change: (at) =>
        writeFileSync(
          join(at.project, 'lf-modules/@acme/crm/node_modules/.package-lock.json'),
          JSON.stringify({ packages: { [`node_modules/${PACKAGE}`]: { version: '1.0.0', integrity: `sha512-${Buffer.alloc(64, 9).toString('base64')}` } } }),
        ),
    }));

  test('a node_modules above the module', () => refusedWith('NODE_MODULE_LOOKUP_ABOVE', { change: (at) => mkdirSync(join(at.project, 'lf-modules/node_modules')) }));

  test('a start file that leads outside the package', () =>
    refusedWith('NODE_MODULE_START_OUTSIDE', {
      change: (at) => {
        const script = join(at.project, 'lf-modules/@acme/crm', START);
        rmSync(script);
        writeFileSync(join(at.scratch, 'elsewhere.js'), '');
        symlinkSync(join(at.scratch, 'elsewhere.js'), script);
      },
    }));

  test('a command that is not node and a file', () =>
    refusedWith('NODE_MODULE_START_UNREADABLE', { installEntry: `name: crm\nkind: adapter\ncommand: [sh, -c, 'node x.js']\n` }));

  test('an env name the tool refuses', () =>
    refusedWith(
      'NODE_MODULE_ENV_REFUSED',
      { installEntry: `${ADAPTER}env:\n  NODE_OPTIONS: --require=/x.js\n` },
      `lf-modules/@acme/crm/node_modules/${PACKAGE}/lf-external.yaml sets NODE_OPTIONS in \`env\`: a Node module's install entry may not set, comparing names in ASCII upper case (a letter outside ASCII is simply another name), a name that begins NODE_, LD_, DYLD_ or npm_config_, nor HOME, PATH, OPENSSL_CONF, MODULE_TOKEN, PORT, MODULE_SOCKET, LF_EXIT_WITH_PARENT, LF_HOST_URL or LF_HOST_TOKEN. @acme/crm was not started.`,
    ));

  test('a capability an adapter is not lent', () =>
    refusedWith(
      'MODULE_CAPABILITY_NOT_LENT',
      { installEntry: `${ADAPTER}capabilities: [connect]\n` },
      '@acme/crm declares the capability connect, which listen-fire lends only to a module that fills a role.',
    ));

  test('a node older than the range admits', () => refusedWith('NODE_MODULE_NODE_MISSING', { engines: '>=99' }));

  test('a link on the way to the module', () =>
    refusedWith('MODULE_FOLDER_LINKED', {
      change: (at) => {
        const real = join(at.scratch, 'real-crm');
        execFileSync('mv', [join(at.project, 'lf-modules/@acme/crm'), real]);
        symlinkSync(real, join(at.project, 'lf-modules/@acme/crm'));
      },
    }));

  test('a package folder that leads outside the module', () =>
    refusedWith('NODE_MODULE_START_OUTSIDE', {
      change: (at) => {
        const packageFolder = join(at.project, 'lf-modules/@acme/crm/node_modules', PACKAGE);
        const elsewhere = join(at.scratch, 'package');
        execFileSync('mv', [packageFolder, elsewhere]);
        symlinkSync(elsewhere, packageFolder);
      },
    }));

  test('an install entry that leads outside the package', () =>
    refusedWith('NODE_MODULE_START_OUTSIDE', {
      change: (at) => {
        const entry = join(at.project, 'lf-modules/@acme/crm/node_modules', PACKAGE, 'lf-external.yaml');
        writeFileSync(join(at.scratch, 'entry.yaml'), ADAPTER);
        rmSync(entry);
        symlinkSync(join(at.scratch, 'entry.yaml'), entry);
      },
    }));

  test('an install entry that is not YAML', () => refusedWith('NODE_MODULE_START_UNREADABLE', { installEntry: 'name: [crm\n' }));

  test('an install entry of a plugin', () => refusedWith('MODULE_KIND_NOT_INSTALLABLE', { installEntry: `name: crm\nkind: plugin\ncommand: [node, ${START}]\n` }));

  test('a start time limit no timer can wait', async () => {
    const at = nodeProject({ installEntry: ADAPTER, startFile: '' });
    await expect(start({ project: at.project, name: '@acme/crm', startTimeoutMs: 0 })).rejects.toThrow('startTimeoutMs must be a whole number of milliseconds from 1 to 2147483647; this is 0');
  });

  test('a lock entry held in a role', async () => {
    const at = { project: freshFolder(), scratch: freshFolder() };
    nodeProject({ project: at, name: 'ocr=@acme/crm', installEntry: ADAPTER, startFile: '' });
    await expect(start({ project: at.project, name: 'ocr=@acme/crm' })).rejects.toMatchObject({ code: 'MODULE_ROLE_NOT_SUPPORTED' });
  });

  test('a module that declares files, which a Node product does not yet carry to it', () =>
    refusedWith(
      'NODE_MODULE_NOT_SERVED',
      { installEntry: `${ADAPTER}capabilities: [files]\n` },
      '@acme/crm declares files (lf.capabilities), which @listen-fire/embed does not yet serve to a Node module it starts. It was not started.',
    ));
});

test('a module whose manifest declares periodic tasks is refused at its start, and its process is stopped', async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const pidFile = join(at.scratch, 'pid');
  nodeProject({ project: at, installEntry: crmEntry(join(at.scratch, 'crm.json'), '  ACME_CRM_PERIODIC: sweep\n'), startFile: crmStart(pidFile) });
  await expect(start({ project: at.project, name: '@acme/crm' })).rejects.toMatchObject({
    code: 'NODE_MODULE_NOT_SERVED',
    message: '@acme/crm declares periodic tasks (periodic: sweep), which @listen-fire/embed does not yet serve to a Node module it starts. It was not started. (NODE_MODULE_NOT_SERVED)',
  });
  expect(gone(pidIn(pidFile))).toBe(true);
});

test('two calls that arrive together after the process ended start it once, and no process is left behind', async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const pids = join(at.scratch, 'pids');
  nodeProject({ project: at, installEntry: crmEntry(join(at.scratch, 'crm.json')), startFile: crmStartDeclaring({ pids }) });
  const crm = await start({ project: at.project, name: '@acme/crm' });
  expect(await runMake(crm)).toMatchObject({ ok: true });
  const [first] = readFileSync(pids, 'utf8').trim().split('\n').map(Number);
  if (first === undefined) throw new Error('the first process noted no pid');
  process.kill(first, 'SIGKILL');
  await until(() => gone(first));
  const together = await Promise.all([runMake(crm), runMake(crm)]);
  expect(together).toMatchObject([{ ok: true }, { ok: true }]);
  const noted = readFileSync(pids, 'utf8').trim().split('\n').map(Number);
  expect(noted).toHaveLength(2);
  await crm.stop();
  for (const pid of noted) expect(gone(pid)).toBe(true);
});

test("two connections of one started module, used at once, each send their own settings with every call", async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const state = join(at.scratch, 'crm.json');
  const declared = JSON.stringify([{ name: 'refused_write_wait_seconds' }, { name: 'region', optional: true }]);
  nodeProject({ project: at, installEntry: crmEntry(state, `  ACME_CRM_SETTINGS: ${JSON.stringify(declared)}\n`), startFile: crmStart(join(at.scratch, 'pid')) });
  const crm = await start({ project: at.project, name: '@acme/crm' });
  const outcomes = await Promise.all([
    runMake(crm, {}, { refused_write_wait_seconds: '0', region: 'eu' }),
    runMake(crm, {}, { refused_write_wait_seconds: '7', region: 'us' }),
  ]);
  expect(outcomes).toMatchObject([{ ok: true }, { ok: true }]);
  const sent: unknown = stateIn(state);
  expect(sent).toMatchObject({ settingsSent: expect.arrayContaining([{ refused_write_wait_seconds: '0', region: 'eu' }, { refused_write_wait_seconds: '7', region: 'us' }]) });
  expect(Reflect.get(Object(sent), 'settingsSent')).toHaveLength(2);
});

test('a module whose manifest declares a poll is refused at its start, and its process is stopped', async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const pids = join(at.scratch, 'pids');
  nodeProject({ project: at, installEntry: crmEntry(join(at.scratch, 'crm.json')), startFile: crmStartDeclaring({ pids, declared: { poll: { intervalSeconds: 300 } }, listed: ['poll'] }) });
  await expect(start({ project: at.project, name: '@acme/crm' })).rejects.toMatchObject({
    code: 'NODE_MODULE_NOT_SERVED',
    message: '@acme/crm declares a poll (poll), which @listen-fire/embed does not yet serve to a Node module it starts. It was not started. (NODE_MODULE_NOT_SERVED)',
  });
  for (const pid of readFileSync(pids, 'utf8').trim().split('\n').map(Number)) expect(gone(pid)).toBe(true);
});

test("a module whose manifest declares a webhook is started, not refused, and its other calls work", async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const state = join(at.scratch, 'crm.json');
  const inbound = { providerKey: 'acme', scheme: 'attio', signatureHeaders: ['attio-signature'] };
  nodeProject({ project: at, installEntry: crmEntry(state), startFile: crmStartDeclaring({ pids: join(at.scratch, 'pids'), declared: { inbound } }) });
  const crm = await start({ project: at.project, name: '@acme/crm' });
  expect(await runMake(crm)).toMatchObject({ ok: true, parked: false });
  expect(stateIn(state)).toMatchObject({ companies: [{ fields: { Name: 'Acme' } }] });
});

test('a call deadline that cannot be waited is refused before anything runs', async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const ran = join(at.scratch, 'ran');
  nodeProject({ project: at, installEntry: crmEntry(join(at.scratch, 'crm.json')), startFile: `require('node:fs').writeFileSync(${JSON.stringify(ran)}, 'ran');` });
  await expect(start({ project: at.project, name: '@acme/crm', callDeadlineMs: 0 })).rejects.toThrow('callDeadlineMs must be a whole number of milliseconds from 1 to 2147483647; this is 0');
  expect(existsSync(ran)).toBe(false);
});

describe('a project that holds both a component and a Node module', () => {
  const KEEPER = '@lf/keeper';
  const KEEPER_WASM = readFileSync(resolve(__dirname, '../../module-kit/__test__/fixtures/keeper/keeper.wasm'));

  /** The keeper component placed beside what `nodeProject` placed, as listen-fire install places it. */
  function withKeeper(at: Placed): void {
    const manifest = { name: KEEPER, protocol: 2, runs: 'component', version: '0.1.0', capabilities: ['state'] };
    const lockPath = join(at.project, 'lf.lock');
    const lock = JSON.parse(readFileSync(lockPath, 'utf8'));
    lock.modules[KEEPER] = {
      checksum: `sha256:${createHash('sha256').update(KEEPER_WASM).digest('hex')}`,
      digest: `sha256:${'a'.repeat(64)}`,
      manifest,
      range: '0.1',
      source: 'ghcr.io/listen-fire/modules/keeper',
      version: '0.1.0',
    };
    writeFileSync(lockPath, JSON.stringify(lock));
    const folder = join(at.project, 'lf-modules/@lf/keeper');
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(manifest, null, 2));
    writeFileSync(join(folder, 'module.wasm'), KEEPER_WASM);
  }

  const BOTH = `import { \`${KEEPER}\` as keeper } from adapters
import { north, k1 } from credentials

far = connect keeper using k1
crm = connect \`@acme/crm\` using north

function both(run: <manual-[:Invocations]->>) {
  listed = far-[r:Notes]-> {
    return r.Text
  }
  write crm-[:Company]-> { Name: "Acme" }
  return listed
}

listen to manual-[:Invocations]-> fire both
`;

  test('loadInstalledModules loads the component and leaves the Node module, which nodeModulesIn names for startInstalledNodeModule', async () => {
    const at = nodeProject({ installEntry: '', startFile: '' });
    const state = join(at.scratch, 'crm.json');
    nodeProject({ project: at, installEntry: crmEntry(state), startFile: crmStart(join(at.scratch, 'pid')) });
    withKeeper(at);
    const loaded = await loadInstalledModules(join(at.project, 'lf-modules'));
    expect(loaded.map((each) => each.package)).toEqual([KEEPER]);
    const names = await nodeModulesIn(join(at.project, 'lf-modules'));
    expect(names).toEqual(['@acme/crm']);
    const crm = await start({ project: at.project, name: '@acme/crm' });
    const keeper = loaded[0];
    if (keeper === undefined || !('module' in keeper)) throw new Error('the keeper is not an adapter');
    const host = createEmbeddedHost({ modules: [keeper, crm.module], moduleHost: () => ({ log: SILENT }) });
    await host.connect('acme', { name: 'north', module: crm.module.module, credential: { token: 'dev-token' } });
    await host.connect('acme', { name: 'k1', module: keeper.module, credential: { token: 'one' } });
    expect(await host.save('acme', { name: 'both', source: BOTH })).toEqual({ saved: true, listens: 1 });
    const [ran] = await host.run('acme', { program: 'both' });
    expect(ran?.outcome).toMatchObject({ ok: true, parked: false });
    expect(stateIn(state)).toMatchObject({ companies: [{ fields: { Name: 'Acme' } }] });
  });

  test('a Node module held in a role is still refused, saying so', async () => {
    const at = { project: freshFolder(), scratch: freshFolder() };
    nodeProject({ project: at, name: 'ocr=@acme/crm', installEntry: crmEntry(join(at.scratch, 'crm.json')), startFile: '' });
    withKeeper(at);
    await expect(loadInstalledModules(join(at.project, 'lf-modules'))).rejects.toMatchObject({
      code: 'MODULE_KIND_NOT_INSTALLABLE',
      message: `ocr=@acme/crm 1.0.0 runs as a Node process (runs: node, npm package ${PACKAGE}). @listen-fire/embed does not start a Node module that fills a role. (MODULE_KIND_NOT_INSTALLABLE)`,
    });
  });

  test("a Node module whose folder does not match the lock is refused, as every entry's file is checked", async () => {
    const at = nodeProject({ installEntry: '', startFile: '' });
    nodeProject({ project: at, installEntry: crmEntry(join(at.scratch, 'crm.json')), startFile: '' });
    withKeeper(at);
    rmSync(join(at.project, 'lf-modules/@acme/crm/node_modules/.package-lock.json'));
    await expect(loadInstalledModules(join(at.project, 'lf-modules'))).rejects.toMatchObject({ code: 'NODE_MODULE_NOT_INSTALLED_HERE' });
  });
});

test("an install entry with no auth is given MODULE_TOKEN, every call carries it, and it stops working with the process", async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  const state = join(at.scratch, 'crm.json');
  const pidFile = join(at.scratch, 'pid');
  const unexpected = join(at.scratch, 'unexpected');
  // Before the CRM runs: every request it is sent that does not carry this process's MODULE_TOKEN is noted.
  const startFile = `const http = require('node:http'); const fs = require('node:fs');
const serve = http.createServer;
http.createServer = (handler) => serve((req, res) => {
  if (req.headers.authorization !== 'Bearer ' + process.env.MODULE_TOKEN) fs.appendFileSync(${JSON.stringify(unexpected)}, String(req.headers.authorization) + '\\n');
  handler(req, res);
});
require('node:module').syncBuiltinESMExports();
${crmStart(pidFile)}`;
  nodeProject({ project: at, installEntry: `name: crm\nkind: adapter\ncommand: [node, ${START}]\nenv:\n  ACME_CRM_STATE: ${JSON.stringify(state)}\n`, startFile });
  const crm = await start({ project: at.project, name: '@acme/crm' });
  const host = createEmbeddedHost({ modules: [crm.module], moduleHost: () => ({ log: SILENT }) });
  await host.connect('acme', { name: 'plain', module: crm.module.module });
  const source = MAKE(crm.module.package).replace('import { north } from credentials\n\n', '').replace(' using north', '');
  expect(await host.save('acme', { name: 'make', source })).toEqual({ saved: true, listens: 1 });
  const [ran] = await host.run('acme', { program: 'make' });
  expect(ran?.outcome).toMatchObject({ ok: true, parked: false });
  expect(stateIn(state)).toMatchObject({ companies: [{ fields: { Name: 'Acme' } }] });
  expect(existsSync(unexpected)).toBe(false);
  await crm.stop();
  expect(gone(pidIn(pidFile))).toBe(true);
});

test("a write's warning from a started module reaches the run's trace", async () => {
  const at = nodeProject({ installEntry: '', startFile: '' });
  nodeProject({ project: at, installEntry: crmEntry(join(at.scratch, 'crm.json'), '  ACME_CRM_WRITE_WARNING: partly\n'), startFile: crmStart(join(at.scratch, 'pid')) });
  const crm = await start({ project: at.project, name: '@acme/crm' });
  const entries: unknown[] = [];
  const host = createEmbeddedHost({
    modules: [crm.module],
    moduleHost: () => ({ log: SILENT }),
    engine: { trace: { append: async ({ entries: added }) => void entries.push(...added) } },
  });
  await host.connect('acme', { name: 'north', module: crm.module.module, credential: { token: 'dev-token' } });
  expect(await host.save('acme', { name: 'make', source: MAKE(crm.module.package) })).toEqual({ saved: true, listens: 1 });
  const [ran] = await host.run('acme', { program: 'make' });
  expect(ran?.outcome).toMatchObject({ ok: true });
  expect(entries.filter((entry) => Reflect.get(Object(entry), 'kind') === 'warning')).toEqual([{ kind: 'warning', code: 'MOVENG_WRITE_WARNING', message: 'acme_crm Company company-1: partly' }]);
});
