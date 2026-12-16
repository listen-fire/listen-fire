// The module test kit's own tests, run against the fixture module
// (test-modules/kit-fixture) and its fake, with the real `listen-fire` binary.

import assert from 'node:assert/strict';
import { createHash, createHmac } from 'node:crypto';
import { spawn, spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, relative, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';

import { lf as lfSync, lfCommand } from './example';
import { lf, ok } from './interactive';

const REPO = resolve(__dirname, '../../../..');
const FIXTURE = join(REPO, 'test-modules/kit-fixture');
// The fixture lives outside the shipped modules, and the rest of this package's tests are run
// with LF_MODULES_DIR naming those: this file's commands must find the fixture whatever it says.
process.env.LF_MODULES_DIR = join(REPO, 'test-modules');
const TOKEN = 'kit-fixture-token';

interface RunningFake {
  /** `http://127.0.0.1:<port>/v1` */
  url: string;
  stop(): void;
}

/** The fixture's fake, started as the module's own `lf.kit.fake` command line does. */
async function startFake(env: Record<string, string> = {}): Promise<RunningFake> {
  const child = spawn('node', ['--require', 'tsx/cjs', 'fake.ts'], { cwd: FIXTURE, env: { ...process.env, ...env }, stdio: ['ignore', 'pipe', 'inherit'] });
  const url = await new Promise<string>((done, fail) => {
    child.once('exit', () => fail(new Error('the fake exited before it listened')));
    createInterface({ input: child.stdout }).on('line', (line) => {
      if (line.startsWith('listening ')) done(line.slice('listening '.length).trim());
    });
  });
  return { url, stop: () => child.kill('SIGKILL') };
}

/** A new project with the fixture connected to `fake` and its write program in place. */
async function fixtureProject(fake: RunningFake): Promise<string> {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-kit-')), 'proj');
  assert.equal(lfSync(join(dir, '..'), 'init', 'proj').code, 0);
  await ok(lf(dir, ['connect', '@lf/kit-fixture', '--yes', '--base-url', fake.url]));
  await ok(lf(dir, ['credential', 'add', '--module', '@lf/kit-fixture', 'kit_test'], { answers: [TOKEN] }));
  copyFileSync(join(FIXTURE, 'kit-writes/create_thing.mvt'), join(dir, 'movements/create_thing.mvt'));
  return dir;
}

test('the fixture connects, checks and runs against its fake', async () => {
  const fake = await startFake();
  let dir: string | undefined;
  try {
    dir = await fixtureProject(fake);
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lfSync(dir, 'run', 'create_thing', '--json');
    assert.equal(ran.code, 0, ran.out);
    const { runs } = JSON.parse(ran.out) as { runs: Array<{ writeRecords: Array<{ recordType: string }> }> };
    assert.equal(runs[0]!.writeRecords[0]!.recordType, 'Thing');
  } finally {
    fake.stop();
    if (dir !== undefined) rmSync(join(dir, '..'), { recursive: true, force: true });
  }
});

test("the first three records the read program keeps are the first three the module gave, in its order", async () => {
  // The kit's read program (the idiom of crates/lf/src/kit/programs.rs: `Number.sort` with one key for all, then keep three) written by hand for the fixture's things;
  // the fixture's fake lists Anvil, Bellows, Chisel, Drill, Ember, in that order.
  const fake = await startFake();
  let dir: string | undefined;
  try {
    dir = await fixtureProject(fake);
    writeFileSync(
      join(dir, 'movements/kit_reads.mvt'),
      `fx = connect \`@lf/kit-fixture\` using kit_test

function kit_reads(run: <manual-[:Invocations]->>) {
  l1 = fx-[r2:Things]-> {
    return r2
  }
  k3 = reduce(Number.sort(l1, (r5) => 0), (k6, r5) => count(k6) < 3 ? [...k6, r5] : k6, [])
  v4 = map(k3, (r7) => {
    return { Name: r7.Name }
  })
  return { Things: { records: count(l1), first: v4 } }
}

listen to manual-[:Invocations]-> fire kit_reads
`,
    );
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lfSync(dir, 'run', 'kit_reads', '--json');
    assert.equal(ran.code, 0, ran.out);
    const { runs } = JSON.parse(ran.out) as { runs: Array<{ returned: unknown }> };
    assert.deepEqual(runs[0]!.returned, { value: { Things: { records: 5, first: [{ Name: 'Anvil' }, { Name: 'Bellows' }, { Name: 'Chisel' }] } } });
  } finally {
    fake.stop();
    if (dir !== undefined) rmSync(join(dir, '..'), { recursive: true, force: true });
  }
});

interface KitOptions {
  env?: Record<string, string>;
  /** The folder holding `kit-fixture`, as `LF_MODULES_DIR`; the repository's `test-modules` by default. */
  modules?: string;
  /** Whether the fresh cache already holds the vendor's description (the default), which the fixture's address can never serve. */
  seeded?: boolean;
  /** What the command is given: the fixture's name by default, or a module's folder. */
  module?: string;
}

/** `listen-fire modules test @lf/kit-fixture <args>`, with a fresh cache. */
function kit(args: string[], { env = {}, modules = join(REPO, 'test-modules'), seeded = true, module = '@lf/kit-fixture' }: KitOptions = {}): { code: number; out: string } {
  const cache = mkdtempSync(join(tmpdir(), 'lf-kit-cache-'));
  if (seeded) {
    const description = readFileSync(join(FIXTURE, 'openapi.yaml'));
    mkdirSync(join(cache, 'descriptions'));
    copyFileSync(join(FIXTURE, 'openapi.yaml'), join(cache, 'descriptions', createHash('sha256').update(description).digest('hex')));
  }
  const [bin, argv] = lfCommand(['modules', 'test', module, ...args]);
  const ran = spawnSync(bin, argv, { cwd: FIXTURE, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', LF_MODULES_DIR: modules, LF_CACHE_DIR: cache, ...env } });
  rmSync(cache, { recursive: true, force: true });
  return { code: ran.status ?? -1, out: `${ran.stdout}${ran.stderr}` };
}

const REPORT = join(FIXTURE, 'kit-report.json');

function reportOk(): unknown {
  assert.ok(existsSync(REPORT), 'the kit wrote no kit-report.json');
  const report: unknown = JSON.parse(readFileSync(REPORT, 'utf8'));
  return typeof report === 'object' && report !== null ? Reflect.get(report, 'ok') : undefined;
}

test("the fixture's clean pass covers everything and writes its report", () => {
  rmSync(REPORT, { force: true });
  const ran = kit([]);
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /covered\s+2 of 2 collections, 1 of 1 links, 1 of 1 creates/);
  assert.match(ran.out, /clean run\s+pass/);
  assert.equal(reportOk(), true);
});

test('a module that reads only the first page fails by name', () => {
  const ran = kit(['--setting', 'fault=first-page-only']);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /FAIL  no list needed a second page/);
  assert.equal(reportOk(), false);
});

test('a run that reports a write it never sent fails by name', () => {
  const ran = kit(['--setting', 'fault=phantom-write']);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /FAIL  create_thing: the run says it wrote, but no write reached the vendor/);
});

test('more records than the engine could follow every link of are covered, and their second page seen', () => {
  // 2,100 things, 500 a page: following every thing's owner would pass the engine's 2,000 module calls a run, and their fields pass the 64 KiB a run keeps of what it returned.
  const ran = kit([], { env: { KIT_FIXTURE_FAKE_THINGS: '2095', KIT_FIXTURE_FAKE_PAGE_SIZE: '500' } });
  assert.match(ran.out, /covered\s+2 of 2 collections, 1 of 1 links, 1 of 1 creates\n(?!  FAIL)/, ran.out);
  assert.doesNotMatch(ran.out, /read nothing|no list needed a second page|the read program failed/, ran.out);
  assert.match(ran.out, /clean run\s+pass/, ran.out);
  assert.match(ran.out, /server error on reads\s+pass/, ran.out);
});

test("the fixture's messages all match the vendor's description", () => {
  const ran = kit([]);
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /the fake rests on\s+the vendor's description \(openapi\.yaml, sha256 [0-9a-f]{12}\)/);
  assert.match(ran.out, /messages\s+\d+ checked against the vendor's description/);
});

test('a module that asks for a field the vendor lacks fails by name', () => {
  const ran = kit(['--setting', 'fault=unknown-field']);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /FAIL  GET \/things request: query parameter with_secrets is not in the vendor's description/);
});

test('a fake that answers a field the vendor lacks fails by name', () => {
  const ran = kit([], { env: { KIT_FIXTURE_FAKE_FAULT: 'extra-field' } });
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /FAIL  GET \/things answer: data\.0\.internal_score is not in the vendor's description/);
});

test('an unseeded cache and an address that cannot be fetched fail by name', () => {
  const ran = kit([], { seeded: false });
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /could not fetch the vendor's description from https:\/\/kit-fixture\.invalid\/openapi\.yaml/);
  assert.match(ran.out, /clean run\s+pass/);
});

test('the fixture passes every pass with no failure', () => {
  const ran = kit([]);
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /slow down\s+pass \(waited 1\.0 s, as asked\)/);
  assert.match(ran.out, /server error on writes\s+pass/);
  assert.match(ran.out, /lost answer on writes\s+pass/);
  assert.match(ran.out, /fails every time on reads\s+pass \(gave up after \d+ tries/);
  assert.match(ran.out, /not signed in\s+pass/);
  assert.match(ran.out, /no failures\./);
});

test('a module that resends a write after a server error fails by name', () => {
  const ran = kit(['--setting', 'fault=resend-write']);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /server error on writes[\s\S]*FAIL  create_thing: the write was sent again after a server error/);
});

test('a module that ignores the wait it was asked for fails by name', () => {
  const ran = kit(['--setting', 'fault=ignore-wait']);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /FAIL  kit_reads: waited 0\.\d s, the vendor asked for 1\.0 s/);
});

/**
 * A copy of the fixture in a temporary folder, to use as `LF_MODULES_DIR`, so a test can change its package.json and write beside it without touching the tracked fixture.
 * Its node_modules is a link to the fixture's: the fake's `tsx` and the module's `@listen-fire/module-kit` resolve as they do in place.
 */
function fixtureCopy(): { modules: string; folder: string } {
  const modules = mkdtempSync(join(tmpdir(), 'lf-kit-modules-'));
  const folder = join(modules, 'kit-fixture');
  const generated = ['node_modules', 'kit-report.json', 'kit-shapes.json'];
  cpSync(FIXTURE, folder, { recursive: true, filter: (from) => from === FIXTURE || !generated.includes(basename(from)) });
  symlinkSync(join(FIXTURE, 'node_modules'), join(folder, 'node_modules'));
  return { modules, folder };
}

test('a module whose creates carry the repeat header it declares passes every pass', (t) => {
  const { modules, folder } = fixtureCopy();
  t.after(() => rmSync(modules, { recursive: true, force: true }));
  const manifest = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  manifest.lf.kit.repeatHeader = 'Idempotency-Key';
  writeFileSync(join(folder, 'package.json'), JSON.stringify(manifest, null, 2));
  const ran = kit(['--setting', 'repeat_header=Idempotency-Key'], { modules, env: { KIT_FIXTURE_FAKE_REPEAT_HEADER: 'Idempotency-Key' } });
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /server error on writes\s+pass/);
  assert.match(ran.out, /lost answer on writes\s+pass/);
  assert.match(ran.out, /no failures\./);
});

const TWO_WRITES = `fx = connect \`@lf/kit-fixture\` using kit_test

function make_two_things(run: <manual-[:Invocations]->>) {
  write fx-[:Things]-> { Name: "Made by the kit", Size: 3 }
  write fx-[:Things]-> { Name: "Made without a size" }
}

listen to manual-[:Invocations]-> fire make_two_things
`;

test('a module that sends one of two writes twice fails by name, by the call that sent it', (t) => {
  const { modules, folder } = fixtureCopy();
  t.after(() => rmSync(modules, { recursive: true, force: true }));
  rmSync(join(folder, 'kit-writes/create_thing.mvt'));
  writeFileSync(join(folder, 'kit-writes/make_two_things.mvt'), TWO_WRITES);
  const ran = kit(['--setting', 'fault=double-sized-write'], { modules });
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /clean run[\s\S]*FAIL  make_two_things: POST \S*\/things was sent 2 times by one createRecord call/);
  // The count over the whole program passes it: the run names two writes, and only one request was repeated.
  assert.doesNotMatch(ran.out, /identical writes reached the vendor/);
});

test('a program that makes two different writes passes every pass when the module sends each once', (t) => {
  const { modules, folder } = fixtureCopy();
  t.after(() => rmSync(modules, { recursive: true, force: true }));
  rmSync(join(folder, 'kit-writes/create_thing.mvt'));
  writeFileSync(join(folder, 'kit-writes/make_two_things.mvt'), TWO_WRITES);
  const ran = kit([], { modules });
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /no failures\./);
});

test('a module that resends a write after a lost answer, with no repeat header, fails by name', () => {
  const ran = kit(['--setting', 'fault=resend-write']);
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /lost answer on writes\s+\d+ of \d+ programs pass[\s\S]*FAIL  create_thing: /);
});

test('live shapes are recorded from a stand-in vendor and then hold the fake to them', async () => {
  const { modules, folder } = fixtureCopy();
  const shapes = join(folder, 'kit-shapes.json');
  const report = join(folder, 'kit-report.json');
  // The stand-in's records have words for ids, which the fixture's own fake never uses, and a field of the account's own that the fake never answers: neither may reach the shape file.
  const standIn = await startFake({ KIT_FIXTURE_FAKE_IDS: 'words', KIT_FIXTURE_FAKE_ACCOUNT_FIELD: 'Salary expectation' });
  // A secrets file of the person's own, which the credential added for the live run must never reach.
  const home = mkdtempSync(join(tmpdir(), 'lf-kit-home-'));
  mkdirSync(join(home, '.config/lf'), { recursive: true });
  const ownSecrets = join(home, '.config/lf/secrets.yaml');
  writeFileSync(ownSecrets, '{}\n');
  chmodSync(ownSecrets, 0o600);
  const cache = mkdtempSync(join(tmpdir(), 'lf-kit-cache-'));
  let live: ReturnType<typeof lf> | undefined;
  try {
    const env = { LF_MODULES_DIR: modules, LF_CACHE_DIR: cache, HOME: home };
    live = lf(FIXTURE, ['modules', 'test', '@lf/kit-fixture', '--live', '--vendor-url', standIn.url], { env });
    await live.line(/fault/i);
    live.answer('');
    await live.line(/repeat_header|header to send/i);
    live.answer('');
    await live.line(/token/i);
    live.answer(TOKEN);
    const { code, out } = await live.done;
    assert.equal(code, 0, out);
    assert.match(out, /shapes of \d+ answers written to .*kit-shapes\.json\n/);
    assert.match(out, /Read the file before you commit it: it holds only the field names and path words your fake already uses, with their types\./);
    assert.match(out, /the real account answered \d+ fields? your fake does not; they are not recorded\n/);
    assert.doesNotMatch(out, /Salary/);
    assert.doesNotMatch(out, /no value was kept/);
    assert.ok(existsSync(shapes), 'no kit-shapes.json was written');
    const recorded = readFileSync(shapes, 'utf8');
    assert.doesNotMatch(recorded, /Seeded thing/);
    assert.match(recorded, /"GET \/things"/);
    assert.match(recorded, /"GET \/people\/\{\}"/);
    assert.doesNotMatch(recorded, /ada|grace|anvil/);
    assert.doesNotMatch(recorded, /Salary/);
    assert.match(recorded, /"owner_id"/);
    assert.ok(!out.includes(TOKEN) && !recorded.includes(TOKEN), 'the credential was printed or recorded');
    assert.equal(readFileSync(ownSecrets, 'utf8'), '{}\n', "the live run wrote to the person's own secrets file");
    assert.ok(!existsSync(report), 'a live run wrote kit-report.json');

    // The fixture declares a description: the shapes are checked on top of it, and the report names the description first.
    const described = kit([], { modules, env: { KIT_FIXTURE_FAKE_FAULT: 'extra-field' } });
    assert.equal(described.code, 1, described.out);
    assert.match(described.out, /the fake rests on\s+the vendor's description \(openapi\.yaml, sha256 [0-9a-f]{12}\), and shapes recorded from the real system \(kit-shapes\.json, recorded \d{4}-\d\d-\d\d\)/);
    assert.match(described.out, /data\.0\.internal_score is not in the vendor's description/);
    assert.match(described.out, /data\.0\.internal_score is not in the answers recorded from the real system/);

    const manifest = join(folder, 'package.json');
    const parsed: unknown = JSON.parse(readFileSync(manifest, 'utf8'));
    assert.ok(typeof parsed === 'object' && parsed !== null);
    Reflect.deleteProperty(Reflect.get(Reflect.get(parsed, 'lf'), 'kit'), 'description');
    writeFileSync(manifest, `${JSON.stringify(parsed, null, 2)}\n`);
    const clean = kit([], { modules });
    assert.equal(clean.code, 0, clean.out);
    assert.match(clean.out, /the fake rests on\s+shapes recorded from the real system \(kit-shapes\.json, recorded \d{4}-\d\d-\d\d\)/);
    const checked = kit([], { modules, env: { KIT_FIXTURE_FAKE_FAULT: 'extra-field' } });
    assert.equal(checked.code, 1, checked.out);
    assert.match(checked.out, /FAIL  GET \/things answer: data\.0\.internal_score is not in the answers recorded from the real system/);

    // Shapes none of which fits the fake's answers are no check at all.
    writeFileSync(shapes, `${JSON.stringify({ version: 1, recordedAt: '2026-12-09T10:00:00Z', answers: { 'GET /elsewhere': 'text' } })}\n`);
    const unmatched = kit([], { modules });
    assert.equal(unmatched.code, 1, unmatched.out);
    assert.match(unmatched.out, /none of the fake's answers matches an answer recorded from the real system \(kit-shapes\.json\); record them again with --live/);
  } finally {
    live?.stop();
    standIn.stop();
    rmSync(modules, { recursive: true, force: true });
    rmSync(home, { recursive: true, force: true });
    rmSync(cache, { recursive: true, force: true });
  }
});

/** What a report says, without its first line, which names the module, nor the times its passes took. */
function verdict(out: string): string {
  return out.split('\n').slice(1).join('\n').replace(/\d+(\.\d+)? s\b/g, '<time>');
}

test("a module's folder anywhere, under a name of its own, is tested by modules test <folder> and gets the fixture's verdict", (t) => {
  const elsewhere = mkdtempSync(join(tmpdir(), 'lf-kit-elsewhere-'));
  t.after(() => rmSync(elsewhere, { recursive: true, force: true }));
  // The folder's name differs from the module's: the name comes from lf.name.
  const folder = join(elsewhere, 'weather');
  const generated = ['node_modules', 'kit-report.json', 'kit-shapes.json'];
  cpSync(FIXTURE, folder, { recursive: true, filter: (from) => from === FIXTURE || !generated.includes(basename(from)) });
  symlinkSync(join(FIXTURE, 'node_modules'), join(folder, 'node_modules'));
  const manifest = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  manifest.lf.name = '@acme/kit-fixture';
  writeFileSync(join(folder, 'package.json'), JSON.stringify(manifest, null, 2));
  // The author's write programs connect the module by its name.
  for (const program of readdirSync(join(folder, 'kit-writes'))) {
    const path = join(folder, 'kit-writes', program);
    writeFileSync(path, readFileSync(path, 'utf8').replaceAll('`@lf/kit-fixture`', '`@acme/kit-fixture`'));
  }

  const byName = kit([]);
  // Given as a path from where the command runs, and found outside LF_MODULES_DIR.
  const byFolder = kit([], { module: relative(FIXTURE, folder) });
  assert.equal(byFolder.code, byName.code, byFolder.out);
  assert.equal(byFolder.code, 0, byFolder.out);
  assert.match(byFolder.out, /^@acme\/kit-fixture tested by listen-fire /);
  assert.equal(verdict(byFolder.out).replaceAll(realpathSync(folder), '<folder>'), verdict(byName.out).replaceAll(FIXTURE, '<folder>'));
  assert.ok(existsSync(join(folder, 'kit-report.json')), "the report was not written in the module's folder");
});

test('a folder with no package.json is refused as the kit\'s own error, in the words publish uses', (t) => {
  const empty = mkdtempSync(join(tmpdir(), 'lf-kit-empty-'));
  t.after(() => rmSync(empty, { recursive: true, force: true }));
  const ran = kit([], { module: empty });
  assert.equal(ran.code, 2, ran.out);
  assert.equal(ran.out, `listen-fire: the kit's own error, not a verdict on the module: ${empty}/package.json cannot be read: it is not there.\n`);
});

const WEATHER = join(REPO, 'test-modules/weather');
/** What each module's own manifest states (modules publish prints the same for weather). */
const WEATHER_PROTOCOL_MINOR = 0;
const FIXTURE_PROTOCOL_MINOR = 0;

/** A folder's module is in no project, so the lines that set a module up in one would be false for it. */
function assertNoSetUpLines(text: string): void {
  assert.ok(!/^set up:|^then:/m.test(text), text);
  assert.ok(!text.includes('listen-fire connect'), text);
}

/** `listen-fire modules show <folder>` run from `cwd`, its output and its error output apart. */
function show(cwd: string, folder: string, args: string[] = []): { code: number; out: string; err: string } {
  const [bin, argv] = lfCommand(['modules', 'show', folder, ...args]);
  const ran = spawnSync(bin, argv, { cwd, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1' } });
  return { code: ran.status ?? -1, out: ran.stdout, err: ran.stderr };
}

/** A folder with no lf.yaml in it or above it. */
function noProject(t: { after(fn: () => void): void }): string {
  const outside = mkdtempSync(join(tmpdir(), 'lf-show-outside-'));
  t.after(() => rmSync(outside, { recursive: true, force: true }));
  for (let folder = outside; folder !== resolve(folder, '..'); folder = resolve(folder, '..')) {
    assert.ok(!existsSync(join(folder, 'lf.yaml')), `${folder} holds an lf.yaml`);
  }
  return outside;
}

test("a built module's folder is shown by modules show <folder>, with no project, protocolMinor and all", (t) => {
  const outside = noProject(t);
  const folder = join(outside, 'weather');
  cpSync(WEATHER, folder, { recursive: true, filter: (from) => from === WEATHER || basename(from) !== 'node_modules' });
  const shown = show(outside, './weather', ['--json']);
  assert.equal(shown.code, 0, `${shown.out}${shown.err}`);
  const doc: unknown = JSON.parse(shown.out);
  assert.ok(typeof doc === 'object' && doc !== null && 'module' in doc && 'protocolMinor' in doc && 'folder' in doc && 'installedAs' in doc, shown.out);
  assert.equal(doc.module, '@acme/weather');
  assert.equal(doc.protocolMinor, WEATHER_PROTOCOL_MINOR, shown.out);
  assert.equal(doc.folder, realpathSync(folder));
  assert.equal(doc.installedAs, null);
  const text = show(outside, folder);
  assert.equal(text.code, 0, `${text.out}${text.err}`);
  assert.ok(text.out.includes(`from the folder ${realpathSync(folder)}, as its WebAssembly file dist/weather.wasm`), text.out);
  assertNoSetUpLines(text.out);
});

test("a module's folder served from its source is shown by modules show <folder>, with no project", (t) => {
  const outside = noProject(t);
  const folder = join(outside, 'fixture');
  const generated = ['node_modules', 'kit-report.json', 'kit-shapes.json'];
  cpSync(FIXTURE, folder, { recursive: true, filter: (from) => from === FIXTURE || !generated.includes(basename(from)) });
  symlinkSync(join(FIXTURE, 'node_modules'), join(folder, 'node_modules'));
  const manifest = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  manifest.lf.name = '@acme/kit-fixture';
  writeFileSync(join(folder, 'package.json'), JSON.stringify(manifest, null, 2));
  const shown = show(outside, folder, ['--json']);
  assert.equal(shown.code, 0, `${shown.out}${shown.err}`);
  const doc: unknown = JSON.parse(shown.out);
  assert.ok(typeof doc === 'object' && doc !== null && 'module' in doc && 'protocolMinor' in doc && 'folder' in doc, shown.out);
  assert.equal(doc.module, '@acme/kit-fixture');
  assert.equal(doc.protocolMinor, FIXTURE_PROTOCOL_MINOR, shown.out);
  assert.equal(doc.folder, realpathSync(folder));
  const text = show(outside, folder);
  assert.equal(text.code, 0, `${text.out}${text.err}`);
  assert.ok(text.out.includes(`from the folder ${realpathSync(folder)}, run from its source with Node`), text.out);
  assertNoSetUpLines(text.out);
});

test('a folder modules show refuses is refused in the words modules test uses', (t) => {
  const outside = noProject(t);
  const shown = show(outside, outside, ['--json']);
  assert.equal(shown.code, 1, `${shown.out}${shown.err}`);
  assert.deepEqual(JSON.parse(shown.out), { error: `${outside}/package.json cannot be read: it is not there.` });
  const tested = kit([], { module: outside });
  assert.equal(tested.out, `listen-fire: the kit's own error, not a verdict on the module: ${outside}/package.json cannot be read: it is not there.\n`);
});

/** A weather copy as `<dir>/<name>`, a module's folder with no `node_modules`. */
function weatherCopy(dir: string, name: string): string {
  const folder = join(dir, name);
  cpSync(WEATHER, folder, { recursive: true, filter: (from) => from === WEATHER || basename(from) !== 'node_modules' });
  return folder;
}

test('a bare word is the project\'s module when it has one, and ./word is always the folder', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'lf-show-word-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const project = join(root, 'proj');
  // The project holds a module of the release's own bundle; this file points the bundle at the test modules.
  const bundle = process.env.LF_MODULES_DIR;
  process.env.LF_MODULES_DIR = join(REPO, 'modules');
  t.after(() => {
    if (bundle === undefined) delete process.env.LF_MODULES_DIR;
    else process.env.LF_MODULES_DIR = bundle;
  });
  const connected = lfSync(project, 'connect', '@lf/stripe', '--yes');
  assert.equal(connected.code, 0, connected.out);
  weatherCopy(project, 'stripe');

  const word = show(project, 'stripe', ['--json']);
  assert.equal(word.code, 0, `${word.out}${word.err}`);
  assert.equal(JSON.parse(word.out).module, '@lf/stripe', word.out);
  assert.equal(JSON.parse(word.out).installedAs, 'stripe', word.out);
  const path = show(project, './stripe', ['--json']);
  assert.equal(path.code, 0, `${path.out}${path.err}`);
  assert.equal(JSON.parse(path.out).module, '@acme/weather');
});

test('a bare word is a folder of that name when the project has no module by it', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'lf-show-word-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const project = join(root, 'proj');
  weatherCopy(project, 'weather');
  const shown = show(project, 'weather', ['--json']);
  assert.equal(shown.code, 0, `${shown.out}${shown.err}`);
  assert.equal(JSON.parse(shown.out).module, '@acme/weather');
});

test('a path never looks for a project, so an lf.yaml above that does not parse does not stop it', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'lf-show-broken-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  writeFileSync(join(root, 'lf.yaml'), 'core: [unclosed\n');
  const inside = join(root, 'work');
  mkdirSync(inside);
  weatherCopy(inside, 'x');
  const shown = show(inside, './x', ['--json']);
  assert.equal(shown.code, 0, `${shown.out}${shown.err}`);
  assert.equal(JSON.parse(shown.out).module, '@acme/weather');
});

test('a bare word that is neither a module of the project nor a folder says both, and what to do', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'lf-show-word-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  assert.equal(lfSync(root, 'init', 'proj').code, 0);
  const inProject = show(join(root, 'proj'), 'nothing', ['--json']);
  assert.equal(inProject.code, 1, `${inProject.out}${inProject.err}`);
  assert.deepEqual(JSON.parse(inProject.out), {
    error: "nothing is not a module of this project and not a folder here. listen-fire modules lists the project's modules. A module's folder is given as a path, such as ./nothing.",
  });
  const outside = noProject(t);
  const alone = show(outside, 'nothing', ['--json']);
  assert.equal(alone.code, 1, `${alone.out}${alone.err}`);
  assert.deepEqual(JSON.parse(alone.out), { error: "there is no folder named nothing here. A module's folder is given as a path, such as ./nothing." });
});

test("a module's name outside a project says that a folder is given as a path", (t) => {
  const outside = noProject(t);
  const shown = show(outside, '@lf/airtable', ['--json']);
  assert.equal(shown.code, 1, `${shown.out}${shown.err}`);
  assert.deepEqual(JSON.parse(shown.out), {
    error: "no lf.yaml here or in any folder above (run `listen-fire init`). A module's folder is given as a path, such as ./weather, and needs no project.",
  });
});

const PIPEDRIVE = join(REPO, 'test-modules/pipedrive');
const PIPEDRIVE_WASM = join(PIPEDRIVE, 'dist/pipedrive.wasm');

function pipedriveBuilt(): void {
  assert.ok(existsSync(PIPEDRIVE_WASM), `${PIPEDRIVE_WASM} is not built: build it: corepack pnpm --filter @listen-fire/pipedrive build:component`);
}

/** A new project of a person's own, not the kit's, whose settings file names `@acme/x` as its component, and a program that connects it, so `check` starts it. */
function projectNamingAcme(t: { after(fn: () => void): void }): string {
  const parent = mkdtempSync(join(tmpdir(), 'lf-not-the-kit-'));
  t.after(() => rmSync(parent, { recursive: true, force: true }));
  assert.equal(lfSync(parent, 'init', 'proj').code, 0);
  const dir = join(parent, 'proj');
  mkdirSync(join(dir, 'externals/x'), { recursive: true });
  writeFileSync(join(dir, 'externals/x/lf-external.yaml'), 'name: x\ncomponent: "@acme/x"\n');
  writeFileSync(join(dir, 'movements/use_x.mvt'), 'fx = connect `x`\n\nfunction use_x(run: <manual-[:Invocations]->>) {\n  return 1\n}\n\nlisten to manual-[:Invocations]-> fire use_x\n');
  return dir;
}

/** `listen-fire check` in `dir`, with the kit's two variables exactly as `kitVariables` gives them, and unset otherwise. */
function checkWith(dir: string, kitVariables: Record<string, string>): { code: number; out: string } {
  const env: NodeJS.ProcessEnv = { ...process.env, NODE_NO_WARNINGS: '1' };
  delete env.LF_KIT_MODULE;
  delete env.LF_KIT_PROJECT;
  const [bin, argv] = lfCommand(['check']);
  const ran = spawnSync(bin, argv, { cwd: dir, encoding: 'utf8', env: { ...env, ...kitVariables } });
  return { code: ran.status ?? -1, out: `${ran.stdout}${ran.stderr}` };
}

test('a project\'s component: "@acme/x" is refused by name', (t) => {
  const ran = checkWith(projectNamingAcme(t), {});
  assert.equal(ran.code, 1, ran.out);
  assert.equal(ran.out, 'listen-fire: external "x": `component:` names a built-in module (`@lf/<name>`), not "@acme/x"\n');
});

test("the kit's variables, set by hand, change nothing for a project that is not the kit's", (t) => {
  pipedriveBuilt();
  const dir = projectNamingAcme(t);
  const elsewhere = mkdtempSync(join(tmpdir(), 'lf-not-the-kit-elsewhere-'));
  t.after(() => rmSync(elsewhere, { recursive: true, force: true }));
  const unset = checkWith(dir, {});
  const byHand: Array<Record<string, string>> = [
    { LF_KIT_MODULE: `@acme/x=${PIPEDRIVE}` },
    { LF_KIT_MODULE: `@acme/x=${PIPEDRIVE}`, LF_KIT_PROJECT: elsewhere },
    { LF_KIT_MODULE: `@acme/x=${PIPEDRIVE}`, LF_KIT_PROJECT: relative(dir, elsewhere) },
  ];
  for (const variables of byHand) {
    assert.deepEqual(checkWith(dir, variables), unset, JSON.stringify(variables));
  }
});

/** Each line of a report, by what it is about (a pass's name), with the failures listed under it; times left out. */
function passes(out: string): Map<string, string[]> {
  const found = new Map<string, string[]>();
  let under: string[] | undefined;
  for (const line of verdict(out).split('\n')) {
    const named = line.match(/^(\S.*?)\s{2,}(\S.*)$/);
    if (named !== null) {
      under = [named[2]!];
      found.set(named[1]!, under);
    } else if (line.startsWith(' ')) {
      under?.push(line.trim());
    } else {
      under = undefined;
    }
  }
  return found;
}

test("a built module's folder, under a name of its own, gets the verdict the module gets by name, pass by pass", { timeout: 10 * 60_000 }, (t) => {
  pipedriveBuilt();
  const elsewhere = mkdtempSync(join(tmpdir(), 'lf-kit-built-'));
  t.after(() => rmSync(elsewhere, { recursive: true, force: true }));
  const folder = join(elsewhere, 'pipedrive');
  const generated = ['node_modules', 'kit-report.json', 'kit-shapes.json'];
  cpSync(PIPEDRIVE, folder, { recursive: true, filter: (from) => from === PIPEDRIVE || !generated.includes(basename(from)) });
  symlinkSync(join(PIPEDRIVE, 'node_modules'), join(folder, 'node_modules'));
  const manifest = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  manifest.lf.name = '@acme/pipedrive';
  writeFileSync(join(folder, 'package.json'), JSON.stringify(manifest, null, 2));
  for (const program of readdirSync(join(folder, 'kit-writes'))) {
    const path = join(folder, 'kit-writes', program);
    writeFileSync(path, readFileSync(path, 'utf8').replaceAll('`@lf/pipedrive`', '`@acme/pipedrive`'));
  }

  const byName = kit([], { module: '@lf/pipedrive' });
  const byFolder = kit([], { module: folder });
  assert.match(byFolder.out, /^@acme\/pipedrive tested by listen-fire /, byFolder.out);
  assert.ok(byFolder.code === 0 || byFolder.code === 1, byFolder.out);
  const [named, foldered] = [passes(byName.out.replaceAll(PIPEDRIVE, '<folder>')), passes(byFolder.out.replaceAll(realpathSync(folder), '<folder>'))];
  assert.deepEqual([...foldered.keys()], [...named.keys()]);
  // Pipedrive's own error text names @lf/pipedrive (test-modules/pipedrive/api_client.ts), so the renamed copy's names neither its connection nor its module.
  const [[namedHead, ...namedFailures], [folderHead, ...folderFailures]] = [named.get('not signed in') ?? [], foldered.get('not signed in') ?? []];
  assert.equal(namedHead, '1 of 2 programs pass', byName.out);
  assert.equal(folderHead, '0 of 2 programs pass', byFolder.out);
  const unnamed = ['FAIL  kit_reads: the error does not name the connection', 'FAIL  create_person: the error does not name the connection'];
  assert.deepEqual(folderFailures.filter((failure) => unnamed.includes(failure)), unnamed, byFolder.out);
  assert.deepEqual(folderFailures.filter((failure) => !unnamed.includes(failure)), namedFailures, byFolder.out);
  named.delete('not signed in');
  foldered.delete('not signed in');
  assert.deepEqual(foldered, named);
});

test('--connect-with is refused by name without --live, as the kit\'s own error', () => {
  const ran = kit(['--connect-with', "{ base: 'x' }"]);
  assert.equal(ran.code, 2, ran.out);
  assert.match(ran.out, /the kit's own error, not a verdict on the module: --connect-with goes with --live/);
});

test('SIGTERM stops the kit as its own error, with its fake and its temporary project', async () => {
  const { modules, folder } = fixtureCopy();
  const pids = join(modules, 'fake-pids');
  const manifest = join(folder, 'package.json');
  const parsed: unknown = JSON.parse(readFileSync(manifest, 'utf8'));
  assert.ok(typeof parsed === 'object' && parsed !== null);
  Reflect.set(Reflect.get(Reflect.get(parsed, 'lf'), 'kit'), 'fake', ['sh', '-c', `echo $$ >> ${pids}; exec node --require tsx/cjs fake.ts`]);
  writeFileSync(manifest, `${JSON.stringify(parsed, null, 2)}\n`);
  const cache = mkdtempSync(join(tmpdir(), 'lf-kit-cache-'));
  try {
    const [bin, argv] = lfCommand(['modules', 'test', '@lf/kit-fixture']);
    const child = spawn(bin, argv, { cwd: folder, env: { ...process.env, NODE_NO_WARNINGS: '1', LF_MODULES_DIR: modules, LF_CACHE_DIR: cache } });
    let out = '';
    child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
    const exited = new Promise<number | null>((done) => child.once('exit', (code) => done(code)));
    const started = Date.now();
    while (!existsSync(pids) || readFileSync(pids, 'utf8').trim() === '') {
      assert.ok(Date.now() - started < 30_000, `the fake never started: ${out}`);
      await new Promise((wait) => setTimeout(wait, 50));
    }
    child.kill('SIGTERM');
    assert.equal(await exited, 2, out);
    assert.match(out, /the kit's own error, not a verdict on the module: stopped/);
    const alive = (pid: number): boolean => {
      try {
        process.kill(pid, 0);
        return true;
      } catch {
        return false;
      }
    };
    const fakes = readFileSync(pids, 'utf8').trim().split('\n').map(Number);
    const gone = Date.now();
    while (fakes.some(alive)) {
      assert.ok(Date.now() - gone < 2_000, `a fake still runs after SIGTERM: ${fakes.filter(alive).join(', ')}`);
      await new Promise((wait) => setTimeout(wait, 50));
    }
    assert.ok(!readdirSync(tmpdir()).some((name) => name.startsWith(`lf-kit-${child.pid}-`)), 'the temporary project was left behind');
  } finally {
    rmSync(modules, { recursive: true, force: true });
    rmSync(cache, { recursive: true, force: true });
  }
});

/** The module is served by this checkout's `serve-module`, which knows refusals. */
const SERVED_HERE = { LF_SERVE_MODULE: process.env.LF_SERVE_MODULE ?? join(REPO, 'apps/cli/node_modules/.bin/serve-module') };

/** The fixture's copy, its Thing declaring one refusal (`Locked`) and its create refused with `kind`. */
function refusingFixtureCopy(kind: string): { modules: string } {
  const { modules, folder } = fixtureCopy();
  const source = readFileSync(join(folder, 'index.ts'), 'utf8');
  const declared = source
    .replace("import { defineModule, type ModuleContext } from 'module-kit';", "import { defineModule, WriteRefusedError, type ModuleContext } from 'module-kit';")
    .replace("  references: [OWNER],\n};\n\nconst PERSON", "  references: [OWNER],\n  refusals: [{ kind: 'Locked', description: 'The thing is locked.', fields: {} }],\n};\n\nconst PERSON")
    .replace('    const name = fields[\'name\'];\n', `    throw new WriteRefusedError({ kind: '${kind}', message: 'the thing is refused as ${kind}', fields: {} });\n    const name = fields['name'];\n`);
  assert.notEqual(declared, source);
  writeFileSync(join(folder, 'index.ts'), declared);
  return { modules };
}

test('a module that refuses with a kind it never declared fails by name; one that refuses with a declared kind is judged as any write not applied', (t) => {
  const undeclared = refusingFixtureCopy('Frozen');
  t.after(() => rmSync(undeclared.modules, { recursive: true, force: true }));
  const ran = kit([], { modules: undeclared.modules, env: SERVED_HERE });
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /`@lf\/kit-fixture` refused a write of `Thing` as `Frozen`, which it never declares/);

  const declared = refusingFixtureCopy('Locked');
  t.after(() => rmSync(declared.modules, { recursive: true, force: true }));
  const again = kit([], { modules: declared.modules, env: SERVED_HERE });
  assert.doesNotMatch(again.out, /which it never declares/);
  assert.match(again.out, /Locked/);
});

/**
 * The fixture's copy with a second type, `Note`, that can be written and never read, declaring one refusal (`Blocked`); its create is refused with `kind`.
 * No collection lists a Note, so nothing the tool shows of what a program reads names it.
 */
function writeOnlyRefusingFixtureCopy(kind: string): { modules: string } {
  const { modules, folder } = fixtureCopy();
  const source = readFileSync(join(folder, 'index.ts'), 'utf8');
  const declared = source
    .replace("import { defineModule, type ModuleContext } from 'module-kit';", "import { defineModule, WriteRefusedError, type ModuleContext } from 'module-kit';")
    .replace("const PEOPLE = 'People';\n", "const PEOPLE = 'People';\nconst NOTE_TYPE_ID = 'kit_fixture:note';\nconst NOTES = 'Notes';\n")
    .replace(
      "    { fieldId: PEOPLE, targetTypeId: PERSON_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: PEOPLE, description: PEOPLE_DESCRIPTION },\n",
      "    { fieldId: PEOPLE, targetTypeId: PERSON_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: PEOPLE, description: PEOPLE_DESCRIPTION },\n    { fieldId: NOTES, targetTypeId: NOTE_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: NOTES, description: 'Notes are written, never read.' },\n",
    )
    .replace(
      'const ENTRY_POINTS: SchemaEntryPoint[] = [\n',
      `const NOTE: SchemaTypeDescriptor = {
  typeId: NOTE_TYPE_ID,
  displayName: 'Note',
  description: 'A note, written and never read.',
  fields: [field('name', 'Name', 'string', { required: true, writable: true })],
  references: [],
  refusals: [{ kind: 'Blocked', description: 'The note is blocked.', fields: {} }],
};

const ENTRY_POINTS: SchemaEntryPoint[] = [
  { typeId: NOTE_TYPE_ID, displayName: 'Note', writable: true, readable: false, collectionName: NOTES, description: 'Notes are written, never read.' },
`,
    )
    .replace('      case PERSON_TYPE_ID:\n        return PERSON;\n', '      case PERSON_TYPE_ID:\n        return PERSON;\n      case NOTE_TYPE_ID:\n        return NOTE;\n')
    .replace('  async createRecord(input: WriteInput): Promise<WriteResult> {\n', `  async createRecord(input: WriteInput): Promise<WriteResult> {\n    if ((await this.resolveTypeRef(input.recordType)) === NOTE_TYPE_ID) throw new WriteRefusedError({ kind: '${kind}', message: 'the note is refused as ${kind}', fields: {} });\n`);
  assert.notEqual(declared, source);
  writeFileSync(join(folder, 'index.ts'), declared);
  rmSync(join(folder, 'kit-writes/create_thing.mvt'));
  writeFileSync(join(folder, 'kit-writes/create_note.mvt'), 'fx = connect `@lf/kit-fixture` using kit_test\n\nfunction create_note(run: <manual-[:Invocations]->>) {\n  write fx-[:Notes]-> { Name: "Made by the kit" }\n}\n\nlisten to manual-[:Invocations]-> fire create_note\n');
  return { modules };
}

test('a refusal declared on a type that is only written is judged against that declaration', (t) => {
  const undeclared = writeOnlyRefusingFixtureCopy('Frozen');
  t.after(() => rmSync(undeclared.modules, { recursive: true, force: true }));
  const refused = kit([], { modules: undeclared.modules, env: SERVED_HERE });
  assert.equal(refused.code, 1, refused.out);
  assert.match(refused.out, /`@lf\/kit-fixture` refused a write of `Note` as `Frozen`, which it never declares/);

  const declared = writeOnlyRefusingFixtureCopy('Blocked');
  t.after(() => rmSync(declared.modules, { recursive: true, force: true }));
  const again = kit([], { modules: declared.modules, env: SERVED_HERE });
  assert.doesNotMatch(again.out, /which it never declares/);
});

const INBOX = join(FIXTURE, 'inbox');
const INBOX_SECRET = 'kit-inbox-secret';

/** A copy of the inbox fixture in a temporary folder, its node_modules a link to the kit fixture's, as the inbox's own resolve through its parent. */
function inboxCopy(t: { after(fn: () => void): void }): string {
  const elsewhere = mkdtempSync(join(tmpdir(), 'lf-kit-inbox-'));
  t.after(() => rmSync(elsewhere, { recursive: true, force: true }));
  const folder = join(elsewhere, 'inbox');
  cpSync(INBOX, folder, { recursive: true, filter: (from) => from === INBOX || basename(from) !== 'kit-report.json' });
  symlinkSync(join(FIXTURE, 'node_modules'), join(folder, 'node_modules'));
  return folder;
}

function signed(body: string): string {
  return `sha256=${createHmac('sha256', INBOX_SECRET).update(body).digest('hex')}`;
}

test('a module whose only write answers a delivered note has that program started by its delivery, in every pass', () => {
  const ran = kit([], { module: INBOX, env: SERVED_HERE });
  assert.equal(ran.code, 0, ran.out);
  assert.match(ran.out, /\nstarted by a delivery\s+reply\n/);
  assert.match(ran.out, /covered\s+0 of 0 collections, 0 of 0 links, 1 of 1 creates\nsecond page\s+not applicable: the module has no collection a program can read/);
  assert.match(ran.out, /clean run\s+pass/);
  assert.match(ran.out, /server error on writes\s+pass/);
  assert.match(ran.out, /lost answer on writes\s+pass/);
  assert.match(ran.out, /no failures\./);
  const report = JSON.parse(readFileSync(join(INBOX, 'kit-report.json'), 'utf8')) as { passes: Array<{ programs: Array<{ program: string; startedBy: string }> }> };
  assert.deepEqual(report.passes[0]!.programs.map((p) => [p.program, p.startedBy]), [['kit_reads', 'hand'], ['reply', 'delivery']]);
  rmSync(join(INBOX, 'kit-report.json'), { force: true });
});

test('a delivery whose signature the module refuses fails its program, with the status', (t) => {
  const folder = inboxCopy(t);
  const manifest = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  manifest.lf.kit.deliveries.programs.reply.headers['x-kit-signature'] = signed('another body');
  writeFileSync(join(folder, 'package.json'), JSON.stringify(manifest, null, 2));
  const ran = kit([], { module: folder, env: SERVED_HERE });
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /FAIL  reply: the delivery for 'reply' was not taken: signature did not verify for external "kit_inbox" \(401\)/);
});

test('a delivery that also starts another program fails by name', (t) => {
  const folder = inboxCopy(t);
  writeFileSync(
    join(folder, 'kit-writes/shout.mvt'),
    'inbox = connect `@lf/kit-inbox` using kit_test\n\nfunction shout(n: <inbox-[:Notes]->>) {\n  write n-[:Replies]-> { Text: "HEARD" }\n}\n\nlisten to inbox-[:Notes]-> fire shout\n',
  );
  const shout = '{"notes":[{"id":"note-2","text":"shout"}]}\n';
  writeFileSync(join(folder, 'kit-deliveries/shout.json'), shout);
  const manifest = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  manifest.lf.kit.deliveries.programs.shout = { body: 'kit-deliveries/shout.json', headers: { 'content-type': 'application/json', 'x-kit-signature': signed(shout) } };
  writeFileSync(join(folder, 'package.json'), JSON.stringify(manifest, null, 2));
  const ran = kit([], { module: folder, env: SERVED_HERE });
  assert.equal(ran.code, 1, ran.out);
  assert.match(ran.out, /FAIL  reply: the delivery for 'reply' also started 'shout': make each program's listen match only its own delivery/);
  assert.doesNotMatch(ran.out, /FAIL  shout:/);
});
