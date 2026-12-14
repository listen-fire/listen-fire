// Which slots' modules a session starts as it opens: `listen-fire drain` starts every
// slot a process module fills, together with the externals, so no run waits
// on a module's start; `listen-fire serve --doors-only` starts only the slots a door
// calls (the limiter, the wake), never the models; a one-shot command
// starts a slot's module at its first call, as ever. A slot module whose
// manifest states another major of the adapter protocol is refused by name
// when it is set up.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { appendFileSync, copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { PROTOCOL_MINOR } from 'engine-contracts';
import { lfBinary } from './lf_bin';
import { project, served } from './example';

const FAKES = resolve(__dirname);
const SLOTS = [
  { name: 'acme_llm', slot: 'models', serve: 'models_module/serve.ts' },
  { name: 'acme_limits', slot: 'limiter', serve: 'limiter_module/serve.ts' },
  { name: 'acme_wake', slot: 'wake', serve: 'wake_module/serve.ts' },
];

/** Where wake deliveries go: nowhere that answers, as no test here counts them. */
const ENV = { NODE_NO_WARNINGS: '1', LF_SECRET__ACME_WAKE__EXTERNAL: 'acme_wake', LF_SECRET__ACME_WAKE__TARGET: 'http://127.0.0.1:9/' };

/** The example project with the three fake slot modules, each noting its
 *  start in `started/<name>` first; the models module takes a second. */
function withSlots(): string {
  const dir = project();
  mkdirSync(join(dir, 'started'));
  for (const { name, slot, serve } of SLOTS) {
    mkdirSync(join(dir, 'externals', name), { recursive: true });
    const node = [process.execPath, '--conditions=movement-engine-internals', '--require', require.resolve('tsx/cjs'), join(FAKES, serve)].map((p) => JSON.stringify(p)).join(' ');
    const pause = slot === 'models' ? 'sleep 1; ' : '';
    const script = `date +%s >> ${JSON.stringify(join(dir, 'started', name))}; ${pause}exec ${node}`;
    const settings = slot === 'wake' ? ['settings:', '  - { name: target, label: where a wake is delivered }'] : [];
    writeFileSync(join(dir, 'externals', name, 'lf-external.yaml'), [`name: ${name}`, 'kind: core', `slot: ${slot}`, `command: [sh, -c, ${JSON.stringify(script)}]`, ...settings, ''].join('\n'));
  }
  appendFileSync(join(dir, 'lf.yaml'), `\ncore:\n${SLOTS.map((s) => `  ${s.slot}: ${s.name}`).join('\n')}\n`);
  return dir;
}

function started(dir: string): string[] {
  return SLOTS.map((s) => s.name).filter((name) => existsSync(join(dir, 'started', name)));
}

function lfIn(dir: string, ...args: string[]): { code: number; out: string } {
  const run = spawnSync(lfBinary(), args, { cwd: dir, encoding: 'utf8', env: { ...process.env, ...ENV } });
  return { code: run.status ?? -1, out: `${run.stdout}${run.stderr}` };
}

test('listen-fire drain starts every slot module as it opens, the slow one with the rest', () => {
  const dir = withSlots();
  const opened = Date.now();
  const drained = lfIn(dir, 'drain', '--until-idle');
  assert.equal(drained.code, 0, drained.out);
  assert.deepEqual(started(dir), ['acme_llm', 'acme_limits', 'acme_wake'], 'models too, though no run called it');
  const at = (name: string) => Number(readFileSync(join(dir, 'started', name), 'utf8').trim().split('\n')[0]);
  assert.ok(Math.abs(at('acme_llm') - at('acme_wake')) <= 1, 'started together');
  assert.ok(Date.now() - opened < 10_000);
});

test('a one-shot command starts a slot module only at its first call', () => {
  const dir = withSlots();
  const ran = lfIn(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(ran.code, 0, ran.out);
  assert.ok(!started(dir).includes('acme_llm'), 'no model call, no models module');
});

test('listen-fire serve --doors-only starts the slots a door calls, never the models', async () => {
  const dir = withSlots();
  const server = await served(dir, ['--doors-only'], ENV);
  try {
    assert.deepEqual(started(dir), ['acme_limits', 'acme_wake']);
  } finally {
    await server.stop();
  }
});

/** The example project with one slot module answering `manifest` as `answered`
 *  (and nothing else), filling the models slot, or the one named. */
function withManifestModule(answered: object, slot: 'models' | 'limiter' = 'models'): string {
  const dir = project();
  const folder = join(dir, 'externals', 'acme_future');
  mkdirSync(folder, { recursive: true });
  copyFileSync(join(FAKES, 'manifest_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'manifest.json'), JSON.stringify({ name: 'acme_future', kind: 'core', slot, methods: slot === 'models' ? ['models.call'] : ['limiter.open', 'limiter.acquire', 'limiter.release', 'limiter.throttle'], ...answered }));
  writeFileSync(join(folder, 'package.json'), JSON.stringify({ name: '@acme/future', version: '3.0.0' }));
  writeFileSync(join(folder, 'lf-external.yaml'), ['name: acme_future', 'kind: core', `slot: ${slot}`, 'command: [node, serve.mjs]', ''].join('\n'));
  appendFileSync(join(dir, 'lf.yaml'), `\ncore:\n  ${slot}: acme_future\n`);
  return dir;
}

test('listen-fire connect refuses a slot module answering a newer protocol major, naming its slot', () => {
  const connected = lfIn(withManifestModule({ protocolVersion: 3 }), 'connect', 'acme_future');
  assert.equal(connected.code, 1, connected.out);
  assert.match(connected.out, new RegExp(String.raw`core module "acme_future" \(models slot\) \(@acme\/future 3\.0\.0\): speaks adapter protocol 3; this listen-fire \([^)]+\) speaks 2\.0–2\.${PROTOCOL_MINOR}\. Upgrade listen-fire\.`));
});

test('listen-fire drain refuses at open a slot module outside the protocol range listen-fire speaks, before it claims work', () => {
  const major = lfIn(withManifestModule({ protocolVersion: 3 }), 'drain', '--until-idle');
  assert.equal(major.code, 1, major.out);
  assert.match(major.out, new RegExp(String.raw`^listen-fire: core module "acme_future" \(models slot\) \(@acme\/future 3\.0\.0\): speaks adapter protocol 3; this listen-fire \([^)]+\) speaks 2\.0–2\.${PROTOCOL_MINOR}\. Upgrade listen-fire\.$`, 'm'));
  const minor = lfIn(withManifestModule({ protocolVersion: 2, protocolMinor: 99 }), 'drain', '--until-idle');
  assert.equal(minor.code, 1, minor.out);
  assert.match(
    minor.out,
    new RegExp(String.raw`^listen-fire: core module "acme_future" \(models slot\) \(@acme\/future 3\.0\.0\) speaks adapter protocol 2\.99; this listen-fire \([^)]+\) speaks 2\.0–2\.${PROTOCOL_MINOR}\. Upgrade listen-fire to a release that speaks 2\.99 \(the protocol's Changes list names it\), or use a @acme\/future that speaks 2\.${PROTOCOL_MINOR} or lower\.$`, 'm'),
  );
});

test('listen-fire drain opens with slot modules that state no minor, as before', () => {
  const dir = withManifestModule({ protocolVersion: 2 });
  const drained = lfIn(dir, 'drain', '--until-idle');
  assert.equal(drained.code, 0, drained.out);
});

test('listen-fire drain names a limiter process that fails at open, not the external whose start called through it', () => {
  const drained = lfIn(withManifestModule({ protocolVersion: 3 }, 'limiter'), 'drain', '--until-idle');
  assert.equal(drained.code, 1, drained.out);
  assert.match(drained.out, new RegExp(String.raw`^listen-fire: core module "acme_future" \(limiter slot\) \(@acme\/future 3\.0\.0\): speaks adapter protocol 3; this listen-fire \([^)]+\) speaks 2\.0–2\.${PROTOCOL_MINOR}\. Upgrade listen-fire\.$`, 'm'));
  assert.doesNotMatch(drained.out, /acme_crm/, 'the external that called through the limiter is not what the user is told');
});
