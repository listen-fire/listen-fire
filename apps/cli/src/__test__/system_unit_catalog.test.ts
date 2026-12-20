// The system unit's catalog: `system` is in every file's scope with no
// import or connect, as `cron` and `manual` are, and `listen-fire check` types
// a listen on its `Events` from crates/lf/data/system_unit.json with no module
// installed. Polling it is not built into this build yet: polling it fails
// by name.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf, lfCommand } from './example';
import { lf as lfAsked, ok } from './interactive';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

function initialised(): string {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-system-unit-')), 'ops');
  assert.equal(lf(join(dir, '..'), 'init', 'ops').code, 0);
  return dir;
}

/** A listen on one kind of event, whose function reads three of its fields. */
const report = (kind: string, read = 'e.Reason') =>
  [
    'function report(e: <system-[:Events]->>) {',
    `  return "\${e.Automation} (\${e.\`Run Id\`}): \${${read}}"`,
    '}',
    `listen to system-[e:Events WHERE e.Kind == "${kind}"]-> fire report`,
    '',
  ].join('\n');

function checked(source: string): { code: number; out: string } {
  const dir = initialised();
  writeFileSync(join(dir, 'movements/report.mvt'), source);
  return lf(dir, 'check');
}

test('a program listens to system with no module installed, and check passes', () => {
  const run = checked(report('Run Failed'));
  assert.equal(run.code, 0, run.out);
});

test('reading a field an Event does not have fails check', () => {
  const run = checked(report('Run Failed', 'e.Reasons'));
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /report\.mvt:2:\d+ error MOV_UNKNOWN_PROPERTY .*Reasons/);
});

test('a kind no event is of fails check', () => {
  const run = checked(report('Run Crashed'));
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /report\.mvt:4:\d+ error MOV_ENUM_UNKNOWN_VALUE .*Run Crashed/);
});

test('a file that binds the name system itself reads its own, as with cron', () => {
  const own = 'function f(system: <number>) {\n  return system\n}\nfunction g() {\n  system = "mine"\n  return system\n}\n';
  const run = checked(own);
  assert.equal(run.code, 0, run.out);
  const connected = checked('sys = connect system\n');
  assert.equal(connected.code, 1, connected.out);
  assert.match(connected.out, /MOV_CONSTRUCT_NOT_ADAPTER 'system' is one of the run host's units/);
});

test('the catalog has the unit, as @lf/system describes its events', async () => {
  const unit = initialised();
  const module = initialised();
  await ok(lfAsked(module, ['connect', '@lf/system', '--yes']));
  const adapter = (dir: string) => {
    const run = lf(dir, 'catalog', '--json');
    assert.equal(run.code, 0, run.out);
    return JSON.parse(run.out).adapters.system;
  };
  const [asUnit, asModule] = [adapter(unit), adapter(module)];
  assert.ok(asUnit.schemas[''].collections.Events.listenable, JSON.stringify(asUnit));
  assert.deepEqual(asUnit.schemas, asModule.schemas);
  assert.equal(asUnit.description, asModule.description);
  assert.deepEqual(asUnit.listenSettingsBecome, asModule.listenSettingsBecome);
  assert.equal(asUnit.package, undefined, 'a unit is installed from no package');
});

test('until its events are built in, polling system fails by name', () => {
  const dir = initialised();
  writeFileSync(join(dir, 'movements/report.mvt'), report('Run Failed'));
  const polled = lf(dir, 'run', '--poll', 'report');
  assert.notEqual(polled.code, 0, polled.out);
  assert.match(polled.out, /system: the unit's events are not built into this build yet, so its edge 'Events' is not polled/);
  const drained = spawnSync(...lfCommand(['drain', '--until-idle']), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1' } });
  assert.match(`${drained.stdout}${drained.stderr}`, /system: the unit's events are not built into this build yet, so its edge 'Events' is not polled/);
});
