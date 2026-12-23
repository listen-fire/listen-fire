// docs/writing-a-module.md, step by step, on the module it shows
// (test-modules/weather): build it, test it against its fake, publish it to a
// registry in memory (fake_registry.ts), add it to a new project, and run a
// program that reads through it. The outputs the page shows are these, with
// the stand-in registry's address written as the page's.

import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { after, test } from 'node:test';

import { refusalFaults } from 'engine-contracts';

import { startFakeRegistry, type FakeRegistry } from './fake_registry';
import { lf } from './interactive';

const WT = resolve(__dirname, '../../../..');
const MODULES = join(WT, 'test-modules');
const WEATHER = join(MODULES, 'weather');
const WASM = join(WEATHER, 'dist/weather.wasm');
// Long and unlike anything else printed, so finding it in the output can only be a leak.
const TOKEN = 'weather-publish-token-4f2a8c1e9b';

const work = mkdtempSync(join(tmpdir(), 'lf-writing-a-module-'));
const env = { LF_CACHE_DIR: join(work, 'cache') };
const stops: (() => Promise<void> | void)[] = [];
after(async () => {
  for (const stop of stops) await stop();
  rmSync(work, { recursive: true, force: true });
});

/** The fake the module's package.json names, started as the kit starts it; its address. */
async function fakeWeather(): Promise<string> {
  const child = spawn('node', ['fake.mjs'], { cwd: WEATHER, stdio: ['ignore', 'pipe', 'inherit'] });
  stops.push(() => void child.kill('SIGTERM'));
  for await (const line of createInterface({ input: child.stdout })) {
    const address = /^listening (\S+)$/.exec(line)?.[1];
    if (address !== undefined) return address;
  }
  throw new Error('fake.mjs ended before it printed its address');
}

async function run(dir: string, args: string[], options: { answers?: string[]; env?: Record<string, string> } = {}): Promise<string> {
  const { code, out } = await lf(dir, args, { ...options, env: { ...env, ...options.env } }).done;
  assert.ok(!out.includes(TOKEN), `the token was printed:\n${out}`);
  assert.equal(code, 0, out);
  return out;
}

/** The page's fenced blocks tagged `language`, in order, each without its fences. */
function blocks(page: string, language: string): string[] {
  return [...page.matchAll(new RegExp(`^\`\`\`${language}\\n([\\s\\S]*?)^\`\`\`$`, 'gm'))].map((block) => block[1] ?? '');
}

/** Type-checks the fragments the refusal section shows against the module kit: the declaration as a record type's descriptor member, the throw inside a function. */
function checkRefusalFragments(page: { declared: string; thrown: string }): void {
  const dir = join(work, 'refusal-fragments');
  mkdirSync(dir, { recursive: true });
  symlinkSync(join(WEATHER, 'node_modules'), join(dir, 'node_modules'));
  const lines = page.thrown.split('\n');
  const imports = lines.filter((line) => line.startsWith('import '));
  const body = lines.filter((line) => !line.startsWith('import '));
  writeFileSync(
    join(dir, 'fragments.ts'),
    [
      "import type { SchemaTypeDescriptor } from '@listen-fire/engine-contracts';",
      ...imports,
      `export const descriptor: Pick<SchemaTypeDescriptor, 'refusals'> = { ${page.declared} };`,
      `export function refuse(): never {\n${body.join('\n')}\n}`,
      '',
    ].join('\n'),
  );
  writeFileSync(join(dir, 'tsconfig.json'), readFileSync(join(WEATHER, 'tsconfig.json'), 'utf8').replace('component.ts', 'fragments.ts'));
  const checked = spawnSync(join(WEATHER, 'node_modules/.bin/tsc'), ['-p', dir], { encoding: 'utf8' });
  assert.equal(checked.status, 0, `the refusal fragments on the page do not type-check:\n${checked.stdout}${checked.stderr}`);
}

/** Type-checks the blocks the sections on hashing, random bytes and state show, against the module kit's own sources: the examples that show a few lines run inside a function with what they use declared, the module's entry file builds on the kit's keeper fixture. */
function checkKitBlocks(shown: { hashing: string; random: string; entry: string; state: string }): void {
  const dir = join(work, 'kit-blocks');
  mkdirSync(dir, { recursive: true });
  symlinkSync(join(WEATHER, 'node_modules'), join(dir, 'node_modules'));
  const KIT = join(WT, 'packages/module-kit');
  const split = (block: string): { imports: string; body: string } => {
    const lines = block.split('\n');
    return { imports: lines.filter((line) => line.startsWith('import ')).join('\n'), body: lines.filter((line) => !line.startsWith('import ')).join('\n') };
  };
  const hashing = split(shown.hashing);
  writeFileSync(
    join(dir, 'hashing.ts'),
    `${hashing.imports}\nexport function check(secret: string, bytes: Uint8Array, header: string): boolean {\n${hashing.body}\nreturn matches;\n}\n`,
  );
  writeFileSync(join(dir, 'random.ts'), `export function draw(): [Uint8Array, string] {\n${shown.random}\nreturn [token, id];\n}\n`);
  writeFileSync(join(dir, 'feed.ts'), `export { keeperModule as default } from '${join(KIT, '__test__/fixtures/keeper/keeper')}';\n`);
  writeFileSync(join(dir, 'component.ts'), shown.entry);
  const state = split(shown.state);
  writeFileSync(join(dir, 'state.ts'), `import type { ModuleContext } from '@listen-fire/module-kit/define';\n${state.imports}\nexport async function keep(ctx: ModuleContext): Promise<void> {\n${state.body}\nvoid [after, seen, won];\n}\n`);
  writeFileSync(
    join(dir, 'tsconfig.json'),
    JSON.stringify({
      extends: join(WEATHER, 'tsconfig.json'),
      compilerOptions: { baseUrl: dir, paths: { '@listen-fire/module-kit/*': [join(KIT, '*')] }, typeRoots: [join(WEATHER, 'node_modules/@types')] },
      include: [join(KIT, 'component/wasi.ts'), 'hashing.ts', 'random.ts', 'component.ts', 'state.ts'],
    }),
  );
  const checked = spawnSync(join(WEATHER, 'node_modules/.bin/tsc'), ['-p', dir], { encoding: 'utf8' });
  assert.equal(checked.status, 0, `the hashing, random bytes and state examples on the page do not type-check against the module kit:\n${checked.stdout}${checked.stderr}`);
}

/** Every line of `excerpt` is a line of `source`, in the order the source has them. Imports are left out unless asked for: a page names the package paths an author uses. */
function assertLinesOf(excerpt: string, source: string, label: string, options: { imports?: boolean } = {}): void {
  const lines = (text: string) => text.split('\n').map((line) => line.trim()).filter((line) => line !== '');
  const held = lines(source);
  let at = 0;
  for (const line of lines(excerpt)) {
    if (line.startsWith('import ') && !options.imports) continue;
    const found = held.indexOf(line, at);
    assert.notEqual(found, -1, `${label} on the page shows a line the module it comes from does not have, in this order: ${line}`);
    at = found + 1;
  }
}

/** Type-checks the examples that stand on their own against the kit and the role slot's sources: `collect` on a source, and the judge's answer, entry and test. */
function checkExampleBlocks(shown: { gather: string; judgeAnswer: string; judgeEntry: string; judgeTest: string }): void {
  const dir = join(work, 'example-blocks');
  mkdirSync(dir, { recursive: true });
  symlinkSync(join(WEATHER, 'node_modules'), join(dir, 'node_modules'));
  const PACKAGES = join(WT, 'packages');
  const lines = shown.gather.split('\n');
  writeFileSync(
    join(dir, 'gather.ts'),
    `${lines.filter((line) => line.startsWith('import ')).join('\n')}\nexport async function gather(source: AsyncIterable<Uint8Array>): Promise<unknown> {\n${lines.filter((line) => !line.startsWith('import ')).join('\n')}\nreturn [whole, FileTooLargeError];\n}\n`,
  );
  writeFileSync(join(dir, 'judge_role.ts'), shown.judgeAnswer);
  writeFileSync(join(dir, 'component.ts'), shown.judgeEntry);
  writeFileSync(join(dir, 'judge.test.ts'), shown.judgeTest);
  writeFileSync(
    join(dir, 'tsconfig.json'),
    JSON.stringify({
      extends: join(WEATHER, 'tsconfig.json'),
      compilerOptions: {
        baseUrl: dir,
        paths: {
          '@listen-fire/module-kit/*': [join(PACKAGES, 'module-kit/*')],
          '@listen-fire/module-runtime/*': [join(PACKAGES, 'module-runtime/*')],
          '@listen-fire/engine-contracts/*': [join(PACKAGES, 'engine-contracts/*')],
        },
        typeRoots: [join(WEATHER, 'node_modules/@types')],
      },
      include: [join(PACKAGES, 'module-kit/component/wasi.ts'), 'gather.ts', 'judge_role.ts', 'component.ts', 'judge.test.ts'],
    }),
  );
  const checked = spawnSync(join(WEATHER, 'node_modules/.bin/tsc'), ['-p', dir], { encoding: 'utf8' });
  assert.equal(checked.status, 0, `the collect and judge examples on the page do not type-check against the module kit and the role slot:\n${checked.stdout}${checked.stderr}`);
}

test('the page shows the files it builds, and the versions the module kit asks for', () => {
  const page = readFileSync(join(WT, 'docs/writing-a-module.md'), 'utf8');
  const tracked = JSON.parse(readFileSync(join(WEATHER, 'package.json'), 'utf8'));
  const kit = JSON.parse(readFileSync(join(WT, 'packages/module-kit/package.json'), 'utf8'));

  // The package file the module builds is the page's first JSON block with an `lf` section; later blocks (the state example) also carry one.
  const manifest = blocks(page, 'json').find((block) => 'lf' in JSON.parse(block));
  assert.deepEqual(JSON.parse(manifest ?? ''), { name: tracked.name, version: tracked.version, lf: tracked.lf });
  // The weather module reads only, so the refusal section's two fragments are not part of it: they are checked below.
  const [component, declared, thrown, functions, recordInput, hashing, random, entry, state, filesEntry, send, put, read, form, gather, resolved, judgeAnswer, judgeEntry, judgeTest, ...otherTs] = blocks(page, 'ts');
  assert.equal(component, readFileSync(join(WEATHER, 'component.ts'), 'utf8'));
  assert.equal(functions, readFileSync(join(MODULES, 'dictionary/component.ts'), 'utf8'), 'the section on functions shows test-modules/dictionary/component.ts');
  assert.ok(page.includes(`\n\`\`\`\n${readFileSync(join(MODULES, 'dictionary/kit-calls/define_ember.mvt'), 'utf8')}\`\`\`\n`), 'the section on functions shows kit-calls/define_ember.mvt');
  // The record input the page declares is the shape of the fixture's `convert` input, less its `date` member.
  const shownInput = new Function(`return { ${recordInput} }`)().params[0];
  const fixtureInput = readFileSync(join(WT, 'apps/cli/src/__test__/pure_filter_module/team.ts'), 'utf8');
  assert.deepEqual(Object.keys(shownInput.type.fields), ['amount', 'base', 'target', 'note']);
  assert.deepEqual(shownInput.type.optional, ['note']);
  assert.equal(shownInput.required, true);
  for (const [member, type] of Object.entries(shownInput.type.fields)) {
    assert.ok(fixtureInput.includes(`${member}: ${JSON.stringify(type).replaceAll('"', "'").replace(/'(\w+)':/g, '$1:').replaceAll('{', '{ ').replaceAll('}', ' }').replaceAll(':', ': ')}`), `the fixture's convert input has the member ${member} the page shows`);
  }
  assert.deepEqual(otherTs, [], 'the page shows a TypeScript block this test does not check');
  assert.ok(declared !== undefined && thrown !== undefined, 'the page does not show the refusal declaration and the refusal thrown');
  assert.ok(hashing !== undefined && random !== undefined && entry !== undefined && state !== undefined, 'the page does not show the hashing, random bytes, state entry and state examples');
  checkKitBlocks({ hashing, random, entry, state });
  assert.ok(
    [filesEntry, send, put, read, form, gather, resolved, judgeAnswer, judgeEntry, judgeTest].every((block) => block !== undefined),
    'the page does not show the files and role module examples this test checks',
  );
  // The files examples are lines of the two fixture modules the page names; the page leaves lines out, never reorders or rewrites them.
  const keeper = readFileSync(join(WT, 'apps/cli/src/__test__/files_keeper_module/module.ts'), 'utf8');
  const keeperEntry = readFileSync(join(WT, 'apps/cli/src/__test__/files_keeper_module/component.ts'), 'utf8')
    .replaceAll(/'(\.\.\/)+packages\/module-kit\//g, "'@listen-fire/module-kit/")
    .replace(/^import \{ filesKeeperModule \} from '\.\/module';\n/m, '');
  assertLinesOf(filesEntry ?? '', keeperEntry, 'the files entry', { imports: true });
  for (const [shown, label] of [[send, 'the wrapped fetch'], [put, 'the put'], [read, 'the upload'], [form, 'the multipart form']] as const) assertLinesOf(shown ?? '', keeper, label);
  assertLinesOf(resolved ?? '', readFileSync(join(WT, 'apps/cli/src/__test__/kit_files_module/module.ts'), 'utf8'), 'resolveFileRef');
  checkExampleBlocks({ gather: gather ?? '', judgeAnswer: judgeAnswer ?? '', judgeEntry: judgeEntry ?? '', judgeTest: judgeTest ?? '' });
  const refusals = new Function(`return { ${declared} }`)().refusals;
  assert.deepEqual(refusalFaults('Record', refusals), [], 'the refusal the page declares is not one a descriptor may carry');
  checkRefusalFragments({ declared, thrown });
  assert.deepEqual(blocks(page, 'js'), [readFileSync(join(WEATHER, 'fake.mjs'), 'utf8')]);

  // The builder does not export its message, so a copy of it runs beside the kit's manifest where neither tool resolves, and prints it.
  const bare = join(work, 'bare-kit');
  mkdirSync(join(bare, 'component'), { recursive: true });
  copyFileSync(join(WT, 'packages/module-kit/component/build.mjs'), join(bare, 'component/build.mjs'));
  writeFileSync(join(bare, 'package.json'), JSON.stringify({ name: 'kit', peerDependencies: kit.peerDependencies }));
  const bareBuild = spawnSync(process.execPath, [join(bare, 'component/build.mjs'), bare], { encoding: 'utf8', env: { ...process.env, NODE_PATH: '' } });
  assert.notEqual(bareBuild.status, 0);
  const shownMessages = page.split('\n').filter((line) => line.startsWith('lf-build-component needs'));
  assert.equal(shownMessages.length, 1, 'the page shows the missing tools message once');
  assert.equal(`${shownMessages[0]}\n`, bareBuild.stderr, 'the missing tools message on the page is not the one the builder prints');

  // The page shows the build tools with the ranges the builder prints, which are the kit's peers.
  const tools = [...page.matchAll(/"(esbuild|componentize-qjs)@([^"]+)"/g)];
  assert.ok(tools.length > 0, 'the page shows no build tool');
  for (const [, tool, range] of tools) assert.equal(range, kit.peerDependencies[tool ?? ''], `${tool}'s range`);

  const engines = /^>=(\d+)\.(\d+)\.0$/.exec(kit.engines.node);
  assert.ok(engines, `the kit's Node range is a new shape (${kit.engines.node}): say it on the page and here`);
  const [, major, minor] = engines;
  assert.ok(page.includes(`needs Node ${major}.${minor} or later`), `the page does not say the kit needs Node ${major}.${minor} or later`);
});

test('the page names only development packages the module has', () => {
  const page = readFileSync(join(WT, 'docs/writing-a-module.md'), 'utf8');
  const tracked = JSON.parse(readFileSync(join(WEATHER, 'package.json'), 'utf8'));
  const sentence = page.split(/(?<=\.) /).find((each) => each.includes('type-check'));
  assert.ok(sentence, 'the page says nothing to an author who type-checks');
  const named = [...sentence.matchAll(/`([^`]+)`/g)].map((match) => match[1] ?? '');
  assert.deepEqual(named, ['typescript', '@types/node']);
  for (const name of named) assert.ok(name in tracked.devDependencies, `the page names ${name}, which test-modules/weather does not list as a development dependency`);
});

test('lf-build-component builds the module named in package.json', () => {
  rmSync(join(WEATHER, 'dist'), { recursive: true, force: true });
  const built = spawnSync(join(WEATHER, 'node_modules/.bin/lf-build-component'), [], { cwd: WEATHER, encoding: 'utf8' });
  assert.equal(built.status, 0, built.stderr);
  assert.equal(built.stdout, `dist/weather.wasm: ${statSync(WASM).size} bytes\n`);
});

test('modules test passes the module against its fake', async () => {
  const out = await run(MODULES, ['modules', 'test', './weather']);
  const shown = out.replace(/^@acme\/weather tested by listen-fire \S+\n/, '').replace(/gave up after (\d+) tries, [\d.]+ s/, 'gave up after $1 tries, <seconds> s');
  assert.equal(
    shown,
    [
      '',
      "the fake rests on           documentation only: nothing a program can check, so the review must check each field against the vendor's pages",
      'covered                     1 of 1 collections, 0 of 0 links, 0 of 0 creates',
      'messages                    not checked: there is no description of the vendor to check them against',
      'clean run                   pass',
      'slow down                   pass (waited 1.0 s, as asked)',
      'server error on reads       pass',
      'server error on writes      not run: it has no program to run',
      'lost answer on reads        pass',
      'lost answer on writes       not run: it has no program to run',
      'fails every time on reads   pass (gave up after 4 tries, <seconds> s)',
      'fails every time on writes  not run: it has no program to run',
      'not signed in               pass (1 try, error names the connection kit_test)',
      '',
      `no failures. Report written to ${WEATHER}/kit-report.json`,
      '',
    ].join('\n'),
  );
});

const file = (): { megabytes: string; checksum: string } => ({
  megabytes: (statSync(WASM).size / 1_000_000).toFixed(1),
  checksum: `sha256:${createHash('sha256').update(readFileSync(WASM)).digest('hex')}`,
});

test('publish --dry-run says what it would send, and sends nothing', async () => {
  const { megabytes, checksum } = file();
  const out = await run(MODULES, ['modules', 'publish', './weather', '--dry-run', '--to', 'ghcr.io/acme/weather']);
  assert.equal(
    out,
    [
      '@acme/weather 0.1.0, to ghcr.io/acme/weather',
      'It runs inside listen-fire as a WebAssembly module. It needs adapter protocol 2.0.',
      'It may send requests to: api.weather.example',
      `Its file is ${megabytes} MB, checksum ${checksum.slice(0, 'sha256:'.length + 12)}.`,
      'Nothing was published (--dry-run).',
      '',
    ].join('\n'),
  );
});

test('publish, then add it to a project, connect it to its fake, and run a program that reads through it', async () => {
  const registry: FakeRegistry = await startFakeRegistry({ pushPassword: TOKEN });
  stops.push(() => registry.close());
  const address = `${registry.address}/acme/weather`;
  const port = registry.address.split(':')[1] ?? '';
  const { megabytes, checksum } = file();

  const published = await run(MODULES, ['modules', 'publish', './weather', '--to', address], { env: { [`LF_REGISTRY_TOKEN_127_0_0_1___${port}`]: TOKEN } });
  assert.equal(
    published,
    [
      `@acme/weather 0.1.0, to ${address}`,
      'It runs inside listen-fire as a WebAssembly module. It needs adapter protocol 2.0.',
      'It may send requests to: api.weather.example',
      `Its file is ${megabytes} MB, checksum ${checksum.slice(0, 'sha256:'.length + 12)}.`,
      `published @acme/weather 0.1.0 to ${address}`,
      `checksum ${checksum}`,
      `To list this release, add the next line to "versions" in the module's entry in the modules list. It is the checksum of the release, which covers the module's file and its manifest.`,
      `"0.1.0": "${registry.tagged('acme/weather').get('0.1.0')}"`,
      `next: listen-fire add ${address}@0.1.0`,
      '',
    ].join('\n'),
  );

  await run(work, ['init', 'trip']);
  const dir = join(work, 'trip');
  const added = await run(dir, ['add', `${address}@0.1`, '--yes']);
  assert.equal(
    added,
    [
      `@acme/weather 0.1.0, from ${address}`,
      'You gave its address, so it is not from the modules list.',
      'It runs inside listen-fire as a WebAssembly module.',
      'It may send requests to: api.weather.example',
      'It may also send requests to an address you give at listen-fire connect --base-url.',
      'added @acme/weather 0.1.0 in lf-modules/@acme/weather (lf.lock pins it)',
      'next: listen-fire connect @acme/weather',
      '',
    ].join('\n'),
  );

  const fake = await fakeWeather();
  const connected = await run(dir, ['connect', '@acme/weather', '--yes', '--base-url', fake]);
  assert.ok(connected.includes('next, a user credential: listen-fire credential add --module weather <name>\n'), connected);
  const credential = await run(dir, ['credential', 'add', '--module', 'weather', 'my_weather'], { answers: ['test-token'] });
  assert.ok(credential.includes('  x = connect `@acme/weather` using my_weather\n'), credential);

  mkdirSync(join(dir, 'movements'), { recursive: true });
  writeFileSync(
    join(dir, 'movements/forecast.mvt'),
    ['weather = connect `@acme/weather` using my_weather', '', 'listen to manual-[:Invocations]-> fire forecast {', '  return weather-[c:Cities WHERE c.Temperature > 15]->.Name', '}', ''].join('\n'),
  );
  // The weather module declares nothing it filters by, so the check warns
  // that every run reads all the cities; a warning, so the check passes.
  const checked = await run(dir, ['check']);
  assert.match(checked, /warning MOV_HOP_FILTER_ENGINE Every run reads all of 'Cities' to apply this WHERE\./);
  assert.ok(checked.endsWith('2 file(s), 0 error(s)\n'), checked);
  const ran = await run(dir, ['run', 'forecast']);
  assert.match(ran, /^run \S+ forecast:forecast completed — 0 write\(s\), 0 trace entries\n {2}returned \["Lisbon","Lagos"\]\n$/);
});
