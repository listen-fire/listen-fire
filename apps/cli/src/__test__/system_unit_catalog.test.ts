// The system unit's catalog: `system` is in every file's scope with no
// import or connect, as `cron` and `manual` are, and `listen-fire check` types
// a listen on its `Events` from crates/lf/data/system_unit.json with no module
// installed. Its events are polled in process (system_module.test.ts).

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf, lfCommand } from './example';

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
  // With no import and no `#`, `connect system` names the package `@lf/system`, which is retired.
  const connected = checked('sys = connect system\n');
  assert.equal(connected.code, 1, connected.out);
  assert.match(connected.out, /report\.mvt:1:7 error MODULE_RETIRED @lf\/system is no longer a module/);
});

test('the catalog has the unit, as @lf/system describes its events', async () => {
  const unit = initialised();
  const module = initialised();
  // `connect @lf/system` is refused (MODULE_RETIRED), so the module is run from its folder, as a project's own.
  mkdirSync(join(module, 'externals/system'), { recursive: true });
  writeFileSync(join(module, 'externals/system/lf-external.yaml'), `name: system\nkind: adapter\nprotocol: 2\nmodule: ${join(REPO, 'modules/system')}\n`);
  const adapter = (dir: string) => {
    const run = lf(dir, 'catalog', '--json');
    assert.equal(run.code, 0, run.out);
    return JSON.parse(run.out).adapters.system;
  };
  const [asUnit, asModule] = [adapter(unit), adapter(module)];
  assert.ok(asUnit.schemas[''].collections.Events.listenable, JSON.stringify(asUnit));
  assert.deepEqual(asUnit.schemas, asModule.schemas);
  // The unit is in scope with no connect, so its description no longer says to connect it.
  assert.match(asUnit.description, /in scope in every file with no import and no connect/);
  assert.deepEqual(asUnit.listenSettingsBecome, asModule.listenSettingsBecome);
  assert.equal(asUnit.package, undefined, 'a unit is installed from no package');
});

const RETIRED =
  "@lf/system is no longer a module: the host's own events are the unit system, in every file's scope with no import or connect. Delete the import and the connect line, and write system-[e:Events WHERE …]-> where you wrote sys-[…]->.";

test('check refuses @lf/system with MODULE_RETIRED and the file and line', () => {
  const listen = 'function report(e: <sys-[:Events]->>) {\n  return e.Reason\n}\nlisten to sys-[e:Events WHERE e.Kind == "Run Failed"]-> fire report\n';
  // The place is the import, or the connect itself (after `sys = `).
  for (const [spelling, header, place] of [
    ['import', 'import { `@lf/system` as system } from adapters\n\nsys = connect system\n', '1:1'],
    ['direct connect', '\nsys = connect `@lf/system`\n', '2:7'],
  ] as const) {
    const run = checked(`${header}\n${listen}`);
    assert.equal(run.code, 1, `${spelling}: ${run.out}`);
    assert.ok(run.out.includes(`movements/report.mvt:${place} error MODULE_RETIRED ${RETIRED}`), `${spelling}: ${run.out}`);
  }
  const dir = initialised();
  const connected = lf(dir, 'connect', '@lf/system', '--yes');
  assert.notEqual(connected.code, 0, connected.out);
  assert.ok(connected.out.includes(`${RETIRED} (MODULE_RETIRED)`), connected.out);
  const listed = lf(dir, 'modules');
  assert.equal(listed.code, 0, listed.out);
  assert.doesNotMatch(listed.out, /@lf\/system/);
});

test('polling system is built in: its first poll arms the listen, with no module', () => {
  const dir = initialised();
  writeFileSync(join(dir, 'movements/report.mvt'), report('Run Failed'));
  const drained = spawnSync(...lfCommand(['drain', '--until-idle']), { cwd: dir, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1' } });
  assert.equal(drained.status, 0, `${drained.stdout}${drained.stderr}`);
  assert.match(`${drained.stdout}${drained.stderr}`, /system: report:report armed; it fires on changes from now/);
});
