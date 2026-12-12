// `@lf/jev` run as the WebAssembly component it ships (modules/jev,
// dist/jev.wasm), through the built listen-fire, against the fake Jev
// (modules/jev/__test__/fake_jev.ts): `jev.score` and `jev.classify` called by
// a program, each answer read back with `listen-fire runs show`. The same
// programs against the module served as a Node process answer the same, and a
// program sees the same functions either way.

import './no_module_process';
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf } from './interactive';
import { ok, within } from './step_helpers';
import { startFakeJev } from '../../../../modules/jev/__test__/fake_jev';

const JEV = resolve(__dirname, '../../../../modules/jev');
const WASM_PATH = join(JEV, 'dist/jev.wasm');
const SERVE_MODULE = resolve(__dirname, '../../node_modules/.bin/serve-module');
const KEY = 'jev_component_key';

const work = mkdtempSync(join(tmpdir(), 'lf-jev-component-'));
after(() => rmSync(work, { recursive: true, force: true }));

const PROGRAMS: Record<string, string> = {
  score: `import { \`@lf/jev\` as jev } from plugins

function score(run: <manual-[:Invocations]->>) {
  return jev.score("We are raising a seed round, café Zürich 東京", "Is this about a round")
}

listen to manual-[:Invocations]-> fire score
`,
  classify: `import { \`@lf/jev\` as jev } from plugins

function classify(run: <manual-[:Invocations]->>) {
  return jev.classify({ subject: "Intro", body: "Hi, a quick intro to Ada at Vireo", cc: "" }, ["pitch", "intro", "spam"], "What kind of email is this?")
}

listen to manual-[:Invocations]-> fire classify
`,
};

interface Shown {
  run?: {
    status?: string;
    error?: unknown;
    returned?: { value?: unknown };
    cost?: unknown;
    trace?: Array<{ kind?: string; plugin?: string }>;
  };
}

async function shown(dir: string, movement: string, env: Record<string, string> = {}): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs'], { env }));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json'], { env }));
  return { record: JSON.parse(out) as Shown, out };
}

async function project(name: string, options: { served: boolean; key: string; address: string }): Promise<string> {
  await ok('init', lf(work, ['init', name]));
  const dir = join(work, name);
  if (options.served) {
    mkdirSync(join(dir, 'externals/jev'), { recursive: true });
    writeFileSync(join(dir, 'externals/jev/lf-external.yaml'), `name: jev\nkind: plugin\nmodule: ${JSON.stringify(JEV)}\n`);
  } else {
    await ok('connect', lf(dir, ['connect', '@lf/jev', '--yes']));
    assert.match(readFileSync(join(dir, 'externals/jev/lf-external.yaml'), 'utf8'), /^component: "@lf\/jev"$/m, 'connect installs jev as its component');
  }
  const env: Record<string, string> = options.served ? { LF_SERVE_MODULE: SERVE_MODULE } : {};
  const added = await ok('credential add', lf(dir, ['credential', 'add', '--module', options.served ? 'jev' : '@lf/jev', 'my_jev'], { answers: [options.key, options.address], env }));
  // A module that offers functions is imported and called, never connected.
  assert.match(added, /import \{ `@lf\/jev` as jev \} from plugins/);
  for (const [movement, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${movement}.mvt`), text);
  assert.match(await ok('check', lf(dir, ['check'], { env })), /0 error\(s\)/);
  return dir;
}

/** What a program sees of the module: its kind, functions and credential in `modules show`, and its plugins in the catalog. */
async function seen(dir: string, module: string, env: Record<string, string> = {}): Promise<unknown> {
  const show = JSON.parse(await ok('modules show', lf(dir, ['modules', 'show', module, '--json'], { env }))) as Record<string, unknown>;
  const catalog = JSON.parse(await ok('catalog', lf(dir, ['catalog', '--json'], { env }))) as { plugins?: Record<string, unknown> };
  return { show: { kind: show.kind, plugins: show.plugins, credentials: show.credentials }, plugins: catalog.plugins };
}

test('@lf/jev as its WebAssembly component: score and classify answer, cost the run, refuse a bad key by name, and match the served module', { timeout: 5 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/jev build:component`);
  const fake = await startFakeJev({ key: KEY });
  try {
    const servedEnv = { LF_SERVE_MODULE: SERVE_MODULE };
    const component = await project('component', { served: false, key: KEY, address: fake.url });
    const served = await project('served', { served: true, key: KEY, address: fake.url });

    const answers: Record<string, unknown> = {};
    for (const [name, expected] of [
      ['score', 0.83],
      ['classify', { label: 'intro', confidence: 0.91 }],
    ] as const) {
      const ran = await within(`run ${name}`, lf(component, ['run', name]).done);
      assert.equal(ran.code, 0, ran.out);
      const { record, out } = await shown(component, name);
      assert.equal(record.run?.status, 'completed', out);
      assert.deepEqual(record.run?.returned?.value, expected, out);
      assert.deepEqual(record.run?.trace?.filter((e) => e.kind === 'plugin').map((e) => e.plugin), [`@lf/jev/${name}`], out);
      assert.ok(Number(JSON.stringify(record.run).match(/"costMicrodollars":\s*(\d+)/)?.[1]) > 0, `a Jev call is priced: ${out}`);
      answers[name] = record.run?.returned?.value;
    }
    // What Jev was asked, as it arrived at the fake: the key, and the labels as options.
    assert.deepEqual(new Set(fake.requests.map((r) => r.authorization)), new Set([`Bearer ${KEY}`]));
    const asked = fake.requests.map((r) => r.body);
    assert.equal(asked[0]?.state, 'We are raising a seed round, café Zürich 東京');
    assert.deepEqual(asked[1]?.state, { subject: 'Intro', body: 'Hi, a quick intro to Ada at Vireo' }, 'the empty field is left out');
    assert.deepEqual(asked[1]?.questions.answer?.criteria, { o0: 'pitch', o1: 'intro', o2: 'spam' });

    // The same programs, the module served as a Node process: the same answers.
    for (const name of ['score', 'classify']) {
      await ok(`run ${name} served`, lf(served, ['run', name], { env: servedEnv }));
      const { record, out } = await shown(served, name, servedEnv);
      assert.equal(record.run?.status, 'completed', out);
      assert.deepEqual(record.run?.returned?.value, answers[name], out);
    }

    // A key Jev refuses fails the run, and the error names the module's credential.
    const refused = await project('refused', { served: false, key: 'wrong-key', address: fake.url });
    const failed = await within('run score refused', lf(refused, ['run', 'score']).done);
    assert.equal(failed.code, 1, failed.out);
    const bad = await shown(refused, 'score');
    assert.equal(bad.record.run?.status, 'failed', bad.out);
    assert.match(JSON.stringify(bad.record.run?.error), /Jev refused the API key \(401\).*apiKey of the @lf\/jev credential/, bad.out);

    // A busy Jev is tried again, and the run still completes.
    fake.failNext(529);
    await ok('run score after an overload', lf(component, ['run', 'score']));
    assert.equal((await shown(component, 'score')).record.run?.status, 'completed');

    // A program sees the same functions, whichever way the module runs.
    assert.deepEqual(await seen(component, '@lf/jev'), await seen(served, 'jev', servedEnv));
  } finally {
    await fake.close();
  }
});
