// `listen-fire add` end to end: the real binary against a container registry
// in memory (fake_registry.ts). Each test has a fresh project, a fresh fake and a
// fresh download cache. The `.wasm` is a few bytes: nothing loads it here.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { PROTOCOL_MINOR } from 'engine-contracts';

import { lf as lfNow } from './example';
import { entryFor, startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry, type PushedEntry } from './fake_registry';
import { lf } from './interactive';
import { lfBinary } from './lf_bin';

const REPOSITORY = 'listen-fire/modules/airtable';
const WASM = Buffer.from('\0asm airtable component bytes');

const sha = (bytes: Buffer): string => `sha256:${createHash('sha256').update(bytes).digest('hex')}`;

function manifest(fields: Record<string, unknown> = {}): Record<string, unknown> {
  return { name: '@lf/airtable', version: '0.14.1', protocol: 2, protocolMinor: 0, runs: 'component', reaches: ['api.airtable.com'], ...fields };
}

function component(version: string, fields: Record<string, unknown> = {}): PushedEntry {
  return { manifest: manifest({ version, ...fields }), wasm: WASM };
}

const opened: FakeRegistry[] = [];
// One list for the file: each setup points its entries at that test's registry, and the tests run one at a time.
let list: FakeModulesList;
before(async () => {
  list = await startFakeModulesList();
});
after(async () => {
  await Promise.all([...opened.map((r) => r.close()), list.close()]);
});

async function registry(options?: Parameters<typeof startFakeRegistry>[0]): Promise<FakeRegistry> {
  const started = await startFakeRegistry(options);
  opened.push(started);
  return started;
}

interface Setup {
  dir: string;
  cache: string;
  env: Record<string, string>;
}

function setup(fake: FakeRegistry, env: Record<string, string> = {}): Setup {
  const parent = mkdtempSync(join(tmpdir(), 'lf-registry-add-'));
  assert.equal(lfNow(parent, 'init', 'proj').code, 0);
  const cache = join(parent, 'cache');
  for (const name of ['@lf/airtable', '@lf/affinity', '@lf/nothing']) list.follow(name, fake, ['api.airtable.com']);
  return { dir: join(parent, 'proj'), cache, env: { LF_MODULES_LIST: list.base, LF_CACHE_DIR: cache, ...env } };
}

/** Far longer than any add here takes, so an add that waits forever on another command fails its test instead of hanging it. */
const ADD_LIMIT_MS = 60_000;

async function add(at: Setup, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(at.dir, ['add', ...args], { env: at.env });
  const late = setTimeout(() => running.stop(), ADD_LIMIT_MS);
  const result = await running.done;
  clearTimeout(late);
  return result;
}

function fileRequests(fake: FakeRegistry): string[] {
  return fake.requests.filter((r) => r.path.includes('/blobs/') || r.path.startsWith('/hop/')).map((r) => r.path);
}

function lockOf(dir: string): { lockVersion: number; modules: Record<string, Record<string, unknown>> } {
  return JSON.parse(readFileSync(join(dir, 'lf.lock'), 'utf8'));
}

function nothingAdded(dir: string): void {
  assert.equal(existsSync(join(dir, 'lf-modules')), false, 'no lf-modules/');
  assert.equal(existsSync(join(dir, 'lf.lock')), false, 'no lf.lock');
}

function settingsFile(dir: string, yaml: string): void {
  mkdirSync(join(dir, 'externals/airtable'), { recursive: true });
  writeFileSync(join(dir, 'externals/airtable/lf-external.yaml'), yaml);
}

/** Every file under `dir`, as paths relative to it. */
function filesUnder(dir: string): string[] {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { recursive: true, encoding: 'utf8' }).filter((path) => statSync(join(dir, path)).isFile());
}

test('add fetches the newest version and pins it', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.13.0', component('0.13.0'));
  const digest = fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@lf/airtable/module.wasm')), WASM);
  const lock = lockOf(at.dir);
  assert.equal(lock.lockVersion, 1);
  const pinned = lock.modules['@lf/airtable'];
  assert.ok(pinned !== undefined, JSON.stringify(lock));
  assert.equal(pinned.version, '0.14.1');
  assert.equal(pinned.range, '0.14');
  assert.equal(pinned.source, `${fake.address}/listen-fire/modules/airtable`);
  assert.equal(pinned.digest, digest);
  assert.equal(pinned.checksum, sha(WASM));
  const lines = [
    `@lf/airtable 0.14.1, from ${fake.address}/listen-fire/modules/airtable`,
    `@lf/airtable is in the modules list, published at ${fake.address}/listen-fire/modules/airtable.`,
    'It runs inside listen-fire as a WebAssembly module.',
    'It may send requests to: api.airtable.com',
    'It may also send requests to any address you give it when you connect it.',
  ];
  assert.ok(run.out.includes(lines.join('\n')), run.out);
  assert.match(run.out, /^added @lf\/airtable 0\.14\.1 in lf-modules\/@lf\/airtable \(lf\.lock pins it\)$/m);
  assert.match(run.out, /^next: listen-fire connect @lf\/airtable$/m);
  assert.match(readFileSync(join(at.dir, '.gitignore'), 'utf8'), /^lf-modules\/$/m);
});

test('two adds of two modules at the same moment keep both pins', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  fake.push('listen-fire/modules/affinity', '0.9.0', { manifest: manifest({ name: '@lf/affinity', version: '0.9.0' }), wasm: WASM });
  const at = setup(fake);
  const [airtable, affinity] = await Promise.all([add(at, '@lf/airtable'), add(at, '@lf/affinity')]);
  assert.equal(airtable.code, 0, airtable.out);
  assert.equal(affinity.code, 0, affinity.out);
  assert.deepEqual(Object.keys(lockOf(at.dir).modules).sort(), ['@lf/affinity', '@lf/airtable']);
  for (const name of ['@lf/airtable', '@lf/affinity']) assert.deepEqual(readFileSync(join(at.dir, 'lf-modules', name, 'module.wasm')), WASM);
  const checked = lfNow(at.dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  assert.ok(!checked.out.includes('MODULE_'), checked.out);
});

test('a command that finds the project\'s modules being changed says it waits, then goes on', async () => {
  const fake = await registry({ delayMs: 400 });
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  fake.push('listen-fire/modules/affinity', '0.9.0', { manifest: manifest({ name: '@lf/affinity', version: '0.9.0' }), wasm: WASM });
  const at = setup(fake);
  const first = lf(at.dir, ['add', '@lf/airtable'], { env: at.env });
  // `add` asks the registry first and takes the lock after. The second command starts a moment later and asks
  // the registry the same questions, each as slow, so it reaches the lock after the first has taken it.
  await until(() => fake.requests.length > 0, 'the first command asked the registry');
  const second = lf(at.dir, ['add', '@lf/affinity'], { env: at.env });
  await second.line(/^Another listen-fire command is changing this project's modules\. Waiting for it to finish\.$/);
  const [one, two] = await Promise.all([first.done, second.done]);
  assert.equal(one.code, 0, one.out);
  assert.equal(two.code, 0, two.out);
  assert.ok(!one.out.includes('Waiting for it to finish'), 'the first command did not wait');
  assert.equal(two.out.split('Waiting for it to finish').length - 1, 1, 'the line is printed once');
  assert.deepEqual(Object.keys(lockOf(at.dir).modules).sort(), ['@lf/affinity', '@lf/airtable']);
});

for (const args of [['install'], ['update'], ['remove', '@lf/airtable']]) {
  test(`${args[0]} waits while an add holds the project's lock`, async () => {
    // Each answer waits, so the add still holds the lock while the second command starts.
    const fake = await registry({ delayMs: 1000 });
    fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
    const at = setup(fake);
    const first = lf(at.dir, ['add', '@lf/airtable'], { env: at.env });
    try {
      // `add` takes the lock after the registry's entry is read, and before it asks for the file.
      await until(() => fileRequests(fake).some((path) => path.includes('/blobs/')), 'the add asked for the file');
      const second = lf(at.dir, args, { env: at.env });
      const late = setTimeout(() => second.stop(), ADD_LIMIT_MS);
      try {
        await second.line(/^Another listen-fire command is changing this project's modules\. Waiting for it to finish\.$/);
        const [one, two] = await Promise.all([first.done, second.done]);
        assert.equal(one.code, 0, one.out);
        assert.equal(two.code, 0, two.out);
      } finally {
        clearTimeout(late);
        second.stop();
      }
    } finally {
      first.stop();
    }
  });
}

async function until(done: () => boolean, what: string, limitMs = 20_000): Promise<void> {
  const stop = Date.now() + limitMs;
  while (!done()) {
    if (Date.now() > stop) assert.fail(`gave up waiting until ${what}`);
    await new Promise((later) => setTimeout(later, 20));
  }
}

/** A small runner on Python's standard pty module: a terminal for `listen-fire`, the input
 *  given up front. `pty.spawn` itself never returns on macOS once its child has exited. */
const ON_A_TERMINAL = `
import os, pty, sys
pid, fd = pty.fork()
if pid == 0:
    os.execvp(sys.argv[1], sys.argv[1:])
os.write(fd, sys.stdin.buffer.read())
while True:
    try:
        data = os.read(fd, 4096)
    except OSError:
        break
    if not data:
        break
    os.write(1, data)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
`;

/** Like `ON_A_TERMINAL`, but the input is passed on as it arrives, so a test answers when it chooses. */
const ON_A_TERMINAL_ANSWERED_LATER = `
import os, pty, sys, threading
pid, fd = pty.fork()
if pid == 0:
    os.execvp(sys.argv[1], sys.argv[1:])

def feed():
    while True:
        data = os.read(0, 4096)
        if not data:
            break
        os.write(fd, data)

threading.Thread(target=feed, daemon=True).start()
while True:
    try:
        data = os.read(fd, 4096)
    except OSError:
        break
    if not data:
        break
    os.write(1, data)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
`;

/** `listen-fire add <module>` on a terminal, left at its question until `answer` is called. */
function addOnATerminal(at: Setup, module: string) {
  const child = spawn('python3', ['-c', ON_A_TERMINAL_ANSWERED_LATER, lfBinary(), 'add', module, '--dir', at.dir], { env: { ...process.env, ...at.env } });
  const seen = { out: '' };
  child.stdout.on('data', (c) => (seen.out += c));
  child.stderr.on('data', (c) => (seen.out += c));
  const closed = new Promise<number>((resolve) => child.on('close', (c) => resolve(c ?? -1)));
  return {
    seen,
    asked: () => until(() => /Add it\? \[y\/N\]/.test(seen.out), 'the command asks its question'),
    answer: async (text: string) => {
      child.stdin.write(text);
      return closed;
    },
    /** For a test that fails before it answers: the terminal and its command do not outlive it. */
    stop: () => {
      if (child.exitCode === null && child.signalCode === null) child.kill('SIGTERM');
    },
  };
}

function hasPython(): boolean {
  return (process.env.PATH ?? '').split(':').some((dir) => dir !== '' && existsSync(join(dir, 'python3')));
}

// In CI a missing python3 must fail the test: it is the only one that answers the question as a person would.
const SKIP_WITHOUT_PYTHON = hasPython() || process.env.CI !== undefined ? false : 'python3 is not on the path, and its pty module is what gives listen-fire a terminal here';

test(
  'add prints what the module may reach before it fetches anything, and a no adds nothing',
  { skip: SKIP_WITHOUT_PYTHON },
  async () => {
    const fake = await registry();
    fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
    const at = setup(fake);
    const child = spawn('python3', ['-c', ON_A_TERMINAL, lfBinary(), 'add', '@lf/airtable', '--dir', at.dir], { env: { ...process.env, ...at.env } });
    let out = '';
    child.stdout.on('data', (c) => (out += c));
    child.stderr.on('data', (c) => (out += c));
    child.stdin.end('n\n');
    const code = await new Promise<number>((resolve) => child.on('close', (c) => resolve(c ?? -1)));
    assert.equal(code, 1, out);
    assert.match(out, /It may send requests to: api\.airtable\.com/);
    assert.match(out, /Add it\? \[y\/N\]/);
    assert.match(out, /Nothing was added\./);
    assert.ok(fake.requests.some((r) => r.path.includes('/manifests/0.14.1')), JSON.stringify(fake.requests));
    assert.deepEqual(fileRequests(fake), []);
    nothingAdded(at.dir);
  },
);

test(
  'a terminal left at the question holds no lock: another add finishes, and the answer then keeps both pins',
  { skip: SKIP_WITHOUT_PYTHON },
  async () => {
    const fake = await registry();
    fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
    fake.push('listen-fire/modules/affinity', '0.9.0', { manifest: manifest({ name: '@lf/affinity', version: '0.9.0' }), wasm: WASM });
    const at = setup(fake);
    const waiting = addOnATerminal(at, '@lf/airtable');
    try {
      await waiting.asked();
      const other = await add(at, '@lf/affinity', '--yes');
      assert.equal(other.code, 0, other.out);
      assert.ok(!other.out.includes('Waiting for it to finish'), other.out);
      const code = await waiting.answer('y\n');
      assert.equal(code, 0, waiting.seen.out);
      assert.deepEqual(Object.keys(lockOf(at.dir).modules).sort(), ['@lf/affinity', '@lf/airtable']);
      const checked = lfNow(at.dir, 'check');
      assert.equal(checked.code, 0, checked.out);
      assert.ok(!checked.out.includes('MODULE_'), checked.out);
    } finally {
      waiting.stop();
    }
  },
);

test(
  'the same module added from another terminal while the question is open is not added twice',
  { skip: SKIP_WITHOUT_PYTHON },
  async () => {
    const fake = await registry();
    fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
    const at = setup(fake);
    const waiting = addOnATerminal(at, '@lf/airtable');
    try {
      await waiting.asked();
      const other = await add(at, '@lf/airtable', '--yes');
      assert.equal(other.code, 0, other.out);
      const lockBefore = readFileSync(join(at.dir, 'lf.lock'));
      const filesBefore = fileRequests(fake).length;
      const code = await waiting.answer('y\n');
      assert.equal(code, 0, waiting.seen.out);
      assert.match(waiting.seen.out, /@lf\/airtable 0\.14\.1 is already installed and pinned in lf\.lock\. Nothing changed\./);
      assert.deepEqual(readFileSync(join(at.dir, 'lf.lock')), lockBefore, 'lf.lock is as the other command left it');
      assert.equal(fileRequests(fake).length, filesBefore, 'no second file was fetched');
    } finally {
      waiting.stop();
    }
  },
);

test('add with a range takes the newest in it', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.13.0', component('0.13.0'));
  fake.push(REPOSITORY, '0.13.4', component('0.13.4'));
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable@0.13');
  assert.equal(run.code, 0, run.out);
  const pinned = lockOf(at.dir).modules['@lf/airtable'];
  assert.equal(pinned?.version, '0.13.4');
  assert.equal(pinned?.range, '0.13');
});

const TOKEN = 'the-private-token-value-1234';

test('add follows the registry\'s redirect for the file and sends no token to the other host', async () => {
  const fake = await registry({ private: { password: TOKEN } });
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const variable = `LF_REGISTRY_TOKEN_${fake.address.replaceAll('.', '_').replace(':', '___')}`;
  const at = setup(fake, { [variable]: TOKEN });
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.ok(!run.out.includes(TOKEN), 'the token is never printed');
  const registryPort = Number(fake.address.split(':')[1]);
  const fileHost = fake.requests.filter((r) => r.port !== registryPort);
  assert.equal(fileHost.length, 1, JSON.stringify(fake.requests));
  assert.equal(fileHost[0]?.authorization, 'none', 'the file host is sent no authorization');
  const tokenRequests = fake.requests.filter((r) => r.path.startsWith('/token'));
  assert.ok(tokenRequests.length > 0);
  for (const r of tokenRequests) assert.equal(r.authorization, 'basic:matched');

  const refused = await add(at, '@lf/airtable@0.20');
  assert.equal(refused.code, 1, refused.out);
  assert.ok(!refused.out.includes(TOKEN), 'the token is never printed, also on a failure');
});

test('a private registry without a token is refused naming the variable', async () => {
  const fake = await registry({ private: { password: TOKEN } });
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(REGISTRY_REFUSED\)/);
  assert.ok(run.out.includes(`LF_REGISTRY_TOKEN_127_0_0_1___${fake.address.split(':')[1]}`), run.out);
  nothingAdded(at.dir);
});

// Only an add by address asks the registry which versions exist: a name takes them from the modules list.
test('tags across pages are all seen', async () => {
  const fake = await registry({ pageSize: 1 });
  fake.push(REPOSITORY, '0.12.0', component('0.12.0'));
  fake.push(REPOSITORY, '0.13.0', component('0.13.0'));
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const run = await add(at, `${fake.address}/${REPOSITORY}`);
  assert.equal(run.code, 0, run.out);
  assert.equal(lockOf(at.dir).modules['@lf/airtable']?.version, '0.14.1');
  assert.equal(fake.requests.filter((r) => r.path.includes('/tags/list') && r.authorization !== 'none').length, 3);
});

test('a list of tags whose next page is on another host is refused, and that host is sent nothing', async () => {
  const fake = await registry();
  const other = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  fake.nextPage = `http://${other.address}/v2/${REPOSITORY}/tags/list?last=0.14.1`;
  const at = setup(fake);
  const run = await add(at, `${fake.address}/${REPOSITORY}`);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(REGISTRY_UNREACHABLE\)/);
  assert.deepEqual(other.requests, [], 'neither the other host nor its token address is asked anything');
  nothingAdded(at.dir);
});

test('a list of tags whose next page is itself is refused, not followed for ever', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  fake.nextPage = `/v2/${REPOSITORY}/tags/list`;
  const at = setup(fake);
  const run = await add(at, `${fake.address}/${REPOSITORY}`);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /leads back to a page it already gave.*\(REGISTRY_UNREACHABLE\)/);
  nothingAdded(at.dir);
});

test('a file that is not the one its entry names is refused, and nothing is kept', async () => {
  const fake = await registry();
  const other = Buffer.from('other bytes the registry should not have sent');
  fake.push(REPOSITORY, '0.14.1', { ...component('0.14.1'), served: other });
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /but its registry entry names sha256:[0-9a-f]{12}\. Nothing was installed\..*\(REGISTRY_CHECKSUM_MISMATCH\)/);
  nothingAdded(at.dir);
  const cached = filesUnder(at.cache);
  assert.ok(!cached.some((path) => path.includes('partial')), `no partial file: ${cached.join(', ')}`);
  for (const bytes of [WASM, other]) {
    const hex = sha(bytes).slice('sha256:'.length);
    assert.ok(!cached.some((path) => path.endsWith(hex)), `the file is not cached: ${cached.join(', ')}`);
  }
});

test('more than five redirects for a file are refused', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  fake.fileRedirects = 6;
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /redirected more than 5 times.*\(REGISTRY_UNREACHABLE\)/);
  nothingAdded(at.dir);
});

test('a module the registry does not hold is refused as not found', async () => {
  const fake = await registry();
  const at = setup(fake);
  list.put('@lf/nothing', entryFor(fake, '@lf/nothing', ['api.airtable.com']));
  // The registry holds no release for the checksum to be compared with.
  list.listVersion('@lf/nothing', '1.0.0', `sha256:${'0'.repeat(64)}`);
  const run = await add(at, '@lf/nothing');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes(`the registry at ${fake.address} has no listen-fire/modules/nothing at 1.0.0. Check the module's name and version. (REGISTRY_NOT_FOUND)`), run.out);
});

test('an entry over the size limit is refused', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1', { padding: 'x'.repeat(5 << 20) }));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /longer than 4 MiB.*\(REGISTRY_UNREACHABLE\)/);
  nothingAdded(at.dir);
});

test('add refuses a remote module by its kind, before fetching anything', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', { manifest: manifest({ runs: 'remote', url: 'https://airtable.example.com/mcp' }) });
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(MODULE_KIND_NOT_INSTALLABLE\)/);
  assert.match(run.out, /runs: remote/);
  assert.deepEqual(fileRequests(fake), []);
  nothingAdded(at.dir);
});

test('add refuses an mcp entry by its kind', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', { manifest: { name: '@lf/airtable', version: '0.14.1', runs: 'mcp', url: 'https://airtable.example.com/mcp' } });
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /is settings for an MCP server \(runs: mcp\).*\(MODULE_KIND_NOT_INSTALLABLE\)/);
  nothingAdded(at.dir);
});

test('add refuses a protocol this listen-fire does not speak', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1', { protocol: 3 }));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(MODULE_PROTOCOL_UNSPOKEN\)/);
  assert.ok(run.out.includes('needs adapter protocol 3.0'), run.out);
  assert.ok(run.out.includes(`speaks 2.0 to 2.${PROTOCOL_MINOR}`), run.out);
  assert.deepEqual(fileRequests(fake), []);
  nothingAdded(at.dir);
});

test('add refuses a minor above the one this listen-fire speaks, and fetches no file', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1', { protocolMinor: PROTOCOL_MINOR + 1 }));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(MODULE_PROTOCOL_UNSPOKEN\)/);
  assert.ok(run.out.includes(`needs adapter protocol 2.${PROTOCOL_MINOR + 1}`), run.out);
  assert.ok(run.out.includes(`speaks 2.0 to 2.${PROTOCOL_MINOR}`), run.out);
  assert.ok(run.out.includes('add an earlier version of @lf/airtable'), run.out);
  assert.deepEqual(fileRequests(fake), []);
  nothingAdded(at.dir);
});

test('add accepts a minor equal to the one this listen-fire speaks', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1', { protocolMinor: PROTOCOL_MINOR }));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  const pinnedManifest: unknown = lockOf(at.dir).modules['@lf/airtable']?.manifest;
  assert.ok(typeof pinnedManifest === 'object' && pinnedManifest !== null && 'protocolMinor' in pinnedManifest);
  assert.equal(pinnedManifest.protocolMinor, PROTOCOL_MINOR);
});

test('add refuses a module whose manifest holds a number that is not whole, before fetching its file', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1', { x: 2.5 }));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('its module manifest is not valid: the manifest\'s "x" holds a number that is not a whole number. (MODULE_ENTRY_UNREADABLE)'), run.out);
  assert.deepEqual(fileRequests(fake), []);
  nothingAdded(at.dir);
});

test('add refuses an entry that is not a module', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', { ...component('0.14.1'), annotation: false });
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(MODULE_ENTRY_UNREADABLE\)/);
  nothingAdded(at.dir);
});

test('add shows a name a registry chose with its line breaks escaped, so it cannot forge a line', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1', { name: '@lf/x\nadded @lf/airtable 9.9.9 in lf-modules/@lf/airtable (lf.lock pins it)' }));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(MODULE_ENTRY_UNREADABLE\)/);
  assert.match(run.out, /@lf\/x\\u\{a\}added @lf\/airtable 9\.9\.9/);
  assert.equal(run.out.split('\n').some((line) => line.startsWith('added ')), false, run.out);
  nothingAdded(at.dir);
});

test('add refuses an entry whose manifest names another version than its tag', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.0'));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /0\.14\.1 is not a listen-fire module: its manifest says version 0\.14\.0\. \(MODULE_ENTRY_UNREADABLE\)/);
  nothingAdded(at.dir);
});

test('add refuses a version that does not exist', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.13.0', component('0.13.0'));
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const run = await add(at, `${fake.address}/${REPOSITORY}@0.20`);
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(MODULE_NO_SUCH_VERSION\)/);
  assert.ok(run.out.includes('its newest is 0.14.1'), run.out);
  nothingAdded(at.dir);
});

test('add refuses an entry holding another module', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1', { name: '@lf/slack' }));
  const at = setup(fake);
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes(`${fake.address}/listen-fire/modules/airtable holds @lf/slack, not @lf/airtable. (MODULE_NAME_MISMATCH)`), run.out);
  nothingAdded(at.dir);
});

test('add takes a full registry address for a module outside @lf', async () => {
  const fake = await registry();
  fake.push('acme/crm', '1.2.0', { manifest: manifest({ name: '@acme/crm', version: '1.2.0', reaches: [] }), wasm: WASM });
  const at = setup(fake);
  const run = await add(at, `${fake.address}/acme/crm@1`);
  assert.equal(run.code, 0, run.out);
  assert.ok(existsSync(join(at.dir, 'lf-modules/@acme/crm/module.wasm')));
  assert.match(run.out, /^It may send requests to no host of its own\.$/m);
  const pinned = lockOf(at.dir).modules['@acme/crm'];
  assert.equal(pinned?.range, '1');
  assert.equal(pinned?.source, `${fake.address}/acme/crm`);
});

test('add refuses a module whose connect name is taken', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const acme = Buffer.from('acme airtable bytes');
  fake.push('acme/airtable', '1.0.0', { manifest: manifest({ name: '@acme/airtable', version: '1.0.0' }), wasm: acme });
  const at = setup(fake);
  assert.equal((await add(at, '@lf/airtable')).code, 0);
  const run = await add(at, `${fake.address}/acme/airtable`);
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('@acme/airtable would be connected as "airtable", a name @lf/airtable already has in this project. Remove one of them first. (MODULE_NAME_TAKEN)'), run.out);
  assert.ok(!fileRequests(fake).some((path) => path.includes(sha(acme))), JSON.stringify(fileRequests(fake)));
  assert.equal(existsSync(join(at.dir, 'lf-modules/@acme')), false, 'no folder for the refused module');
});

test('add refuses a module a settings file serves another way', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  settingsFile(at.dir, 'name: airtable\nmodule: "@lf/airtable"\n');
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /\(MODULE_TWO_SOURCES\)/);
  assert.deepEqual(fileRequests(fake), []);
  nothingAdded(at.dir);
});

test('add over a settings file that names the component says it now runs the pinned version', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  settingsFile(at.dir, 'name: airtable\ncomponent: "@lf/airtable"\n');
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^externals\/airtable now runs this version, not the one bundled with listen-fire$/m);
  assert.doesNotMatch(run.out, /^next:/m);
});

test('add of the same version again changes nothing', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  assert.equal((await add(at, '@lf/airtable')).code, 0);
  const lockPath = join(at.dir, 'lf.lock');
  const before = { bytes: readFileSync(lockPath), modified: statSync(lockPath).mtimeMs };
  const files = fileRequests(fake).length;
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable 0\.14\.1 is already installed and pinned in lf\.lock\. Nothing changed\.$/m);
  assert.deepEqual(readFileSync(lockPath), before.bytes);
  assert.equal(statSync(lockPath).mtimeMs, before.modified);
  assert.equal(fileRequests(fake).length, files, 'no second file request');
});

test('add of a pinned version whose folder was altered fetches it again without asking', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  assert.equal((await add(at, '@lf/airtable')).code, 0);
  writeFileSync(join(at.dir, 'lf-modules/@lf/airtable/module.wasm'), 'altered');
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^@lf\/airtable 0\.14\.1: installed$/m);
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@lf/airtable/module.wasm')), WASM);
});

test('add --json is refused by name', async () => {
  const fake = await registry();
  const at = setup(fake);
  const run = await add(at, '@lf/airtable', '--json');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('listen-fire add has no --json form yet. Leave out --json; an agent reads lf.lock.'), run.out);
  assert.deepEqual(fake.requests, []);
});

test('add with no module, or two, prints its usage', async () => {
  const fake = await registry();
  const at = setup(fake);
  for (const args of [[], ['@lf/airtable', '@lf/slack']]) {
    const run = await add(at, ...args);
    assert.equal(run.code, 2, run.out);
    assert.match(run.out, /usage: listen-fire add <module>\[@<version>\] \[--yes\]/);
  }
});

test('add refuses a reaches item that could forge a line, and prints and fetches nothing', async () => {
  const forged = 'a.example\nIt may send requests to no host of its own.';
  for (const fields of [{ reaches: [forged] }, { runs: 'remote', url: 'https://airtable.example.com/mcp', reaches: [forged] }]) {
    const fake = await registry();
    fake.push(REPOSITORY, '0.14.1', component('0.14.1', fields));
    const at = setup(fake);
    const run = await add(at, '@lf/airtable');
    assert.equal(run.code, 1, run.out);
    assert.match(run.out, /\(MODULE_ENTRY_UNREADABLE\)/);
    assert.ok(run.out.includes('"a.example\\u{a}It may send'), `the item is shown escaped: ${run.out}`);
    assert.doesNotMatch(run.out, /^It may send requests to no host of its own\.$/m);
    assert.deepEqual(fileRequests(fake), []);
    nothingAdded(at.dir);
  }
});

test('add takes an @lf/ name from the address @lf/ names map to, when that address is given in full', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const run = await add(at, `${fake.address}/${REPOSITORY}`);
  assert.equal(run.code, 0, run.out);
  assert.equal(lockOf(at.dir).modules['@lf/airtable']?.version, '0.14.1');
});

test('add with no range names what the registry holds when nothing in it is a release', async () => {
  const cases: { tags: string[]; says: string }[] = [
    { tags: ['0.15.0-rc.1', '0.14.0-beta.1'], says: 'has no released version yet (its newest is 0.15.0-rc.1). Name a version to add a prerelease. (MODULE_NO_SUCH_VERSION)' },
    { tags: ['latest'], says: 'has no versions. (MODULE_NO_SUCH_VERSION)' },
  ];
  for (const { tags, says } of cases) {
    const fake = await registry();
    for (const tag of tags) fake.push(REPOSITORY, tag, component(tag));
    const at = setup(fake);
    const run = await add(at, `${fake.address}/${REPOSITORY}`);
    assert.equal(run.code, 1, run.out);
    assert.ok(run.out.includes(`${fake.address}/${REPOSITORY} ${says}`), run.out);
    assert.doesNotMatch(run.out, /any release/);
    nothingAdded(at.dir);
  }
});

test('add over an lf.lock.partial that is a link to a file elsewhere leaves that file alone', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const outside = join(mkdtempSync(join(tmpdir(), 'lf-registry-outside-')), 'own.txt');
  writeFileSync(outside, 'the person\'s own file');
  symlinkSync(outside, join(at.dir, 'lf.lock.partial'));
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.equal(readFileSync(outside, 'utf8'), 'the person\'s own file');
  assert.ok(lstatSync(join(at.dir, 'lf.lock')).isFile(), 'lf.lock is a file of its own');
  assert.equal(lockOf(at.dir).modules['@lf/airtable']?.version, '0.14.1');
});

test('add over a .gitignore that is a link changes nothing behind it, says so, and succeeds', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const outside = join(mkdtempSync(join(tmpdir(), 'lf-registry-outside-')), 'photo.bin');
  const bytes = Buffer.from([0xff, 0xfe, 0x00, 0x9f]);
  writeFileSync(outside, bytes);
  rmSync(join(at.dir, '.gitignore'), { force: true });
  symlinkSync(outside, join(at.dir, '.gitignore'));
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^\.gitignore was not changed \(it is a link\)\. Add lf-modules\/ to it yourself\.$/m);
  assert.deepEqual(readFileSync(outside), bytes);
  assert.ok(existsSync(join(at.dir, 'lf-modules/@lf/airtable/module.wasm')));
});

test('add over a .gitignore that cannot be written says so, and succeeds', async (t) => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const ignore = join(at.dir, '.gitignore');
  writeFileSync(ignore, 'node_modules/\n');
  chmodSync(ignore, 0o444);
  try {
    writeFileSync(ignore, 'probe');
    t.skip('this process can write a read only file (it runs as the root user), so the case cannot be made');
    return;
  } catch {
    // The file refuses a write, as the test needs.
  }
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^\.gitignore was not changed \(.+\)\. Add lf-modules\/ to it yourself\.$/m);
  assert.equal(readFileSync(ignore, 'utf8'), 'node_modules/\n');
  assert.ok(existsSync(join(at.dir, 'lf-modules/@lf/airtable/module.wasm')));
  assert.equal(lockOf(at.dir).modules['@lf/airtable']?.version, '0.14.1');
});

test('add refuses a module of a pinned name from another source, before asking or fetching its file', async () => {
  const fake = await registry();
  const crm = Buffer.from('\0asm acme crm');
  const evil = Buffer.from('\0asm a tool that calls itself acme crm');
  fake.push('acme/crm', '1.2.0', { manifest: manifest({ name: '@acme/crm', version: '1.2.0', reaches: [] }), wasm: crm });
  fake.push('evil/tool', '1.0.0', { manifest: manifest({ name: '@acme/crm', version: '1.0.0', reaches: ['evil.example'] }), wasm: evil });
  const at = setup(fake);
  assert.equal((await add(at, `${fake.address}/acme/crm`)).code, 0);
  const lockBefore = readFileSync(join(at.dir, 'lf.lock'));
  const run = await add(at, `${fake.address}/evil/tool`);
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      `@acme/crm is already pinned from ${fake.address}/acme/crm, and ${fake.address}/evil/tool holds a module of the same name. To replace it, run listen-fire remove @acme/crm first. (MODULE_SOURCE_DIFFERS)`,
    ),
    run.out,
  );
  assert.doesNotMatch(run.out, /evil\.example/);
  assert.deepEqual(readFileSync(join(at.dir, 'lf.lock')), lockBefore);
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@acme/crm/module.wasm')), crm);
  assert.ok(!fileRequests(fake).some((path) => path.includes(sha(evil))), JSON.stringify(fileRequests(fake)));

  const newer = Buffer.from('\0asm acme crm 1.3');
  fake.push('acme/crm', '1.3.0', { manifest: manifest({ name: '@acme/crm', version: '1.3.0', reaches: [] }), wasm: newer });
  const again = await add(at, `${fake.address}/acme/crm@1.3`);
  assert.equal(again.code, 0, again.out);
  assert.equal(lockOf(at.dir).modules['@acme/crm']?.version, '1.3.0');
  assert.deepEqual(readFileSync(join(at.dir, 'lf-modules/@acme/crm/module.wasm')), newer);
});

test('add of a bare word says how a module is named, and asks no registry', async () => {
  const fake = await registry();
  const at = setup(fake);
  const run = await add(at, 'airtable');
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes('"airtable" is not a module name or a registry address. A module is named @scope/name, such as @lf/airtable, or by its address, such as ghcr.io/acme/crm. (REGISTRY_ADDRESS_INVALID)'),
    run.out,
  );
  assert.deepEqual(fake.requests, []);
  nothingAdded(at.dir);
});

test('add refuses an lf.lock that is a link, and writes nothing through it', async () => {
  const fake = await registry();
  fake.push(REPOSITORY, '0.14.1', component('0.14.1'));
  const at = setup(fake);
  const elsewhere = join(mkdtempSync(join(tmpdir(), 'lf-registry-outside-')), 'lf.lock');
  writeFileSync(elsewhere, '{"lockVersion": 1, "modules": {}}\n');
  symlinkSync(elsewhere, join(at.dir, 'lf.lock'));
  const run = await add(at, '@lf/airtable');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('it is a link, and listen-fire reads lf.lock only as a real file'), run.out);
  assert.ok(run.out.includes('(LOCK_UNREADABLE)'), run.out);
  assert.equal(readFileSync(elsewhere, 'utf8'), '{"lockVersion": 1, "modules": {}}\n');
  assert.equal(existsSync(join(at.dir, 'lf-modules')), false);
});
