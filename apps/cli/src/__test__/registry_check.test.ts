// `listen-fire check` verifies lf-modules/ against lf.lock first, with no network,
// and reports each problem as a finding of lf.lock. The lock file and the folder
// are laid by hand here; `add` and `install` have their own tests.

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { PROTOCOL_MINOR } from 'engine-contracts';

import { lf } from './example';

const BYTES_A = Buffer.from('module bytes A');
const BYTES_B = Buffer.from('module bytes B, not the pinned ones');

const sha = (bytes: Buffer) => `sha256:${createHash('sha256').update(bytes).digest('hex')}`;

function manifest(name: string): Record<string, unknown> {
  return { name, version: '0.14.0', protocol: 2, protocolMinor: 0, runs: 'component', reaches: ['api.example.com'] };
}

function locked(name: string, pinned: Buffer): Record<string, unknown> {
  const short = name.split('/')[1];
  return {
    checksum: sha(pinned),
    digest: sha(Buffer.from(`the registry entry of ${name}`)),
    manifest: manifest(name),
    range: '0.14',
    source: `ghcr.io/listen-fire/modules/${short}`,
    version: '0.14.0',
  };
}

function writeLock(dir: string, modules: Record<string, Record<string, unknown>>, lockVersion = 1): void {
  writeFileSync(join(dir, 'lf.lock'), `${JSON.stringify({ lockVersion, modules }, null, 2)}\n`);
}

function writeFolder(dir: string, name: string, bytes: Buffer): void {
  const folder = join(dir, 'lf-modules', name);
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(manifest(name)));
  writeFileSync(join(folder, 'module.wasm'), bytes);
}

function newProject(): string {
  const parent = mkdtempSync(join(tmpdir(), 'lf-registry-check-'));
  assert.equal(lf(parent, 'init', 'proj').code, 0);
  return join(parent, 'proj');
}

function withImport(dir: string): void {
  mkdirSync(join(dir, 'movements'), { recursive: true });
  writeFileSync(join(dir, 'movements/uses.mvt'), 'import { `@lf/airtable` as airtable } from adapters\n');
}

interface Diagnostic {
  code: string;
  severity: string;
  file: string;
  message: string;
}

function diagnostics(dir: string): { code: number; ok: boolean; found: Diagnostic[] } {
  const run = lf(dir, 'check', '--json');
  const doc: { ok: boolean; diagnostics: Diagnostic[] } = JSON.parse(run.out);
  return { code: run.code, ok: doc.ok, found: doc.diagnostics };
}

test('check reports an altered installed module and starts nothing', () => {
  const dir = newProject();
  writeLock(dir, { '@lf/airtable': locked('@lf/airtable', BYTES_A) });
  writeFolder(dir, '@lf/airtable', BYTES_B);
  withImport(dir);
  const run = lf(dir, 'check');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /^lf\.lock: .*MODULE_CHECKSUM_MISMATCH.*$/m);
  assert.match(run.out, /^lf\.lock: .*listen-fire install.*\(MODULE_CHECKSUM_MISMATCH\)$/m);
  assert.match(run.out, /^1 error\(s\) in lf-modules\/$/m);
  const lines = run.out.split('\n').filter((line) => line !== '');
  assert.equal(lines.length, 2, `only the finding and the count, nothing from a module: ${run.out}`);
});

test('check --json lists each problem as a diagnostic of lf.lock', () => {
  const dir = newProject();
  writeLock(dir, { '@lf/airtable': locked('@lf/airtable', BYTES_A), '@lf/slack': locked('@lf/slack', BYTES_A) });
  writeFolder(dir, '@lf/airtable', BYTES_B);
  const { code, ok, found } = diagnostics(dir);
  assert.equal(code, 1);
  assert.equal(ok, false);
  assert.deepEqual(found.map((d) => d.code).sort(), ['MODULE_CHECKSUM_MISMATCH', 'MODULE_NOT_INSTALLED']);
  for (const d of found) {
    assert.equal(d.severity, 'error');
    assert.ok(d.file.endsWith('lf.lock'), d.file);
  }
});

test('a stray folder is a warning and check still passes', () => {
  const dir = newProject();
  writeFolder(dir, '@lf/stray', BYTES_A);
  writeLock(dir, {});
  const run = lf(dir, 'check');
  assert.equal(run.code, 0, run.out);
  assert.match(run.out, /^lf\.lock: warning: .*\(MODULE_NOT_LOCKED\)$/m);
  const json = diagnostics(dir);
  assert.equal(json.code, 0);
  assert.equal(json.ok, true);
  assert.deepEqual(json.found.map((d) => [d.code, d.severity]), [['MODULE_NOT_LOCKED', 'warning']]);
});

test('an unknown lock format is refused by name', () => {
  const dir = newProject();
  writeLock(dir, {}, 2);
  const run = lf(dir, 'check');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /^lf\.lock: .*\(LOCK_FORMAT_UNKNOWN\)$/m);
  const json = diagnostics(dir);
  assert.equal(json.code, 1);
  assert.deepEqual(json.found.map((d) => d.code), ['LOCK_FORMAT_UNKNOWN']);
  assert.ok(json.found[0]?.file.endsWith('lf.lock'));
});

test('a lock file that is not JSON is refused by name', () => {
  const dir = newProject();
  writeFileSync(join(dir, 'lf.lock'), 'this is not json');
  const run = lf(dir, 'check');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /^lf\.lock: .*\(LOCK_UNREADABLE\)$/m);
  assert.deepEqual(diagnostics(dir).found.map((d) => d.code), ['LOCK_UNREADABLE']);
});

test('a lock field this listen-fire does not know is refused by name', () => {
  const unknown = (field: string) =>
    new RegExp(`^lf\\.lock: lf\\.lock has a field this listen-fire does not know: ${field}\\. A newer listen-fire wrote it\\. Upgrade listen-fire, then run the command again\\. \\(LOCK_FIELD_UNKNOWN\\)$`, 'm');
  const dir = newProject();
  writeFileSync(join(dir, 'lf.lock'), `${JSON.stringify({ lockVersion: 1, modules: {}, signedBy: 'x' }, null, 2)}\n`);
  const top = lf(dir, 'check');
  assert.equal(top.code, 1, top.out);
  assert.match(top.out, unknown('signedBy'));
  assert.deepEqual(diagnostics(dir).found.map((d) => [d.code, d.file.endsWith('lf.lock')]), [['LOCK_FIELD_UNKNOWN', true]]);
  writeLock(dir, { '@lf/airtable': { ...locked('@lf/airtable', BYTES_A), 'integrity\n': 'x' } });
  const entry = lf(dir, 'check');
  assert.equal(entry.code, 1, entry.out);
  assert.match(entry.out, unknown('modules\\.@lf/airtable\\.integrity\\\\u\\{a\\}'));
});

test('two modules that would be connected under one name are refused', () => {
  const dir = newProject();
  writeLock(dir, { '@lf/airtable': locked('@lf/airtable', BYTES_A), '@other/airtable': locked('@other/airtable', BYTES_A) });
  writeFolder(dir, '@lf/airtable', BYTES_A);
  writeFolder(dir, '@other/airtable', BYTES_A);
  const run = lf(dir, 'check');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /^lf\.lock: @other\/airtable would be connected as "airtable", a name @lf\/airtable already has in this project\. Remove one of them first\. \(MODULE_NAME_TAKEN\)$/m);
});

test('a project without lf.lock checks as before', () => {
  const dir = newProject();
  const run = lf(dir, 'check');
  assert.equal(run.code, 0, run.out);
  assert.equal(run.out, '1 file(s), 0 error(s)\n');
  assert.deepEqual(JSON.parse(lf(dir, 'check', '--json').out), { ok: true, files: 1, errors: 0, diagnostics: [] });
});

function withAdapter(dir: string, name: string): void {
  mkdirSync(join(dir, 'movements'), { recursive: true });
  writeFileSync(join(dir, 'movements/uses.mvt'), `import { \`${name}\` as thing } from adapters\n`);
}

const unknown = (name: string) => new RegExp(`^.*uses\\.mvt:1:1 error MOV_IMPORT_UNKNOWN Unknown adapter '${name.replace('/', '\\/')}' in 'adapters'$`, 'm');
const hintFor = (name: string, module: string) => `If ${name} is a module from the registry, run listen-fire add ${module}.`;

test('an adapter nothing supplies keeps its diagnostic and gains a hint to run add', () => {
  const dir = newProject();
  withAdapter(dir, '@acme/crm');
  const run = lf(dir, 'check');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, unknown('@acme/crm'));
  const lines = run.out.split('\n');
  const at = lines.findIndex((line) => line.includes('MOV_IMPORT_UNKNOWN'));
  assert.equal(lines[at + 1], hintFor('@acme/crm', '@acme/crm'), 'the hint is the line under the diagnostic');
  assert.match(run.out, /^\d+ file\(s\), 1 error\(s\)$/m);
  const json = lf(dir, 'check', '--json');
  assert.equal(json.code, 1);
  const doc: { errors: number; diagnostics: (Diagnostic & { hint?: string })[] } = JSON.parse(json.out);
  assert.equal(doc.errors, 1);
  assert.deepEqual(doc.diagnostics.map((d) => [d.code, d.severity, d.hint]), [['MOV_IMPORT_UNKNOWN', 'error', hintFor('@acme/crm', '@acme/crm')]]);
  assert.match(doc.diagnostics[0]?.message ?? '', /^Unknown adapter '@acme\/crm' in 'adapters'$/);
});

test('a bare adapter name is a module of the lf scope in the hint, a misspelling included', () => {
  const dir = newProject();
  withAdapter(dir, '@lf/airtabel');
  const run = lf(dir, 'check');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, unknown('airtabel'));
  assert.ok(run.out.includes(`\n${hintFor('airtabel', '@lf/airtabel')}\n`), run.out);
});

test('a program with no unknown adapter prints no hint', () => {
  const dir = newProject();
  const run = lf(dir, 'check');
  assert.equal(run.code, 0, run.out);
  assert.ok(!run.out.includes('listen-fire add'), run.out);
});

test('a name that cannot be a module name gets its diagnostic and no hint', () => {
  const dir = newProject();
  withAdapter(dir, 'Not A Module');
  const run = lf(dir, 'check');
  assert.equal(run.code, 1, run.out);
  assert.match(run.out, /MOV_IMPORT_UNKNOWN Unknown adapter 'Not A Module' in 'adapters'/);
  assert.ok(!run.out.includes('listen-fire add'), run.out);
  const doc: { diagnostics: Record<string, unknown>[] } = JSON.parse(lf(dir, 'check', '--json').out);
  assert.ok(doc.diagnostics.every((d) => !('hint' in d)));
});

test('a connection to the project\'s own module with no settings file gets no hint', () => {
  const dir = newProject();
  mkdirSync(join(dir, 'movements'), { recursive: true });
  writeFileSync(join(dir, 'movements/uses.mvt'), 'crm = connect #acme_crm\n');
  const run = lf(dir, 'check');
  assert.ok(!run.out.includes('listen-fire add'), run.out);
  const doc: { diagnostics: Record<string, unknown>[] } = JSON.parse(lf(dir, 'check', '--json').out);
  assert.ok(doc.diagnostics.every((d) => !('hint' in d)));
});

const HOSTILE = 'x\n\u001b[2Kadded @lf/airtable 9.9.9';
const HOSTILE_SHOWN = 'x\\u{a}\\u{1b}[2Kadded @lf/airtable 9.9.9';

type Entries = Record<string, Record<string, unknown>>;

function airtableWith(edit: (entry: Record<string, unknown>) => void): Entries {
  const entry = locked('@lf/airtable', BYTES_A);
  edit(entry);
  return { '@lf/airtable': entry };
}

const badLocks: [string, () => Entries, string][] = [
  ['a key that is not a module name', () => ({ [HOSTILE]: locked('@lf/airtable', BYTES_A) }), `"${HOSTILE_SHOWN}" is not a module name`],
  ['a version that is not one', () => airtableWith((e) => (e.version = HOSTILE)), `@lf/airtable has a "version" that is not a version (${HOSTILE_SHOWN})`],
  ['a digest that is not one', () => airtableWith((e) => (e.digest = HOSTILE)), `@lf/airtable has a "digest" that is not a sha256 digest (${HOSTILE_SHOWN})`],
  ['a checksum that is not one', () => airtableWith((e) => (e.checksum = HOSTILE)), `@lf/airtable has a "checksum" that is not a sha256 digest (${HOSTILE_SHOWN})`],
  ['a source that is not an address', () => airtableWith((e) => (e.source = HOSTILE)), `@lf/airtable has a "source" that is not a registry address (${HOSTILE_SHOWN})`],
  ['a range that is not one', () => airtableWith((e) => (e.range = HOSTILE)), `@lf/airtable has a "range" that is not a version range (${HOSTILE_SHOWN})`],
  ['a range that does not hold its version', () => airtableWith((e) => (e.range = '0.15')), '@lf/airtable has the "range" 0.15, which does not hold its "version" 0.14.0'],
  ['a manifest of another version', () => airtableWith((e) => (e.manifest = { ...manifest('@lf/airtable'), version: HOSTILE })), `the manifest for @lf/airtable says version ${HOSTILE_SHOWN}, not 0.14.0`],
  ['a manifest of another module', () => airtableWith((e) => (e.manifest = manifest('@lf/other'))), 'the manifest for @lf/airtable names @lf/other'],
  ['a manifest that is not a module manifest', () => airtableWith((e) => (e.manifest = { ...manifest('@lf/airtable'), runs: HOSTILE })), 'the manifest for @lf/airtable is not a module manifest: '],
  ['a component with no checksum', () => airtableWith((e) => delete e.checksum), '@lf/airtable runs as a component but has no "checksum"'],
];

for (const [why, entries, said] of badLocks) {
  test(`check reports a lock entry with ${why} as LOCK_UNREADABLE, escaped`, () => {
    const dir = newProject();
    writeLock(dir, entries());
    writeFolder(dir, '@lf/airtable', BYTES_A);
    const run = lf(dir, 'check');
    assert.equal(run.code, 1, run.out);
    assert.ok(run.out.includes(`lf.lock: lf.lock cannot be read: ${said}`), run.out);
    assert.match(run.out, /^lf\.lock: lf\.lock cannot be read: .*\(LOCK_UNREADABLE\)$/m);
    assert.ok(!run.out.includes('\u001b') && !run.out.includes(HOSTILE), `nothing printed raw: ${JSON.stringify(run.out)}`);
    const json = diagnostics(dir);
    assert.equal(json.code, 1);
    assert.deepEqual(json.found.map((d) => [d.code, d.file.endsWith('lf.lock')]), [['LOCK_UNREADABLE', true]]);
    assert.ok(!json.found.some((d) => d.message.includes('\u001b') || d.message.includes('\n')), JSON.stringify(json.found));
  });
}

test('check refuses an installed module that needs a newer adapter protocol', () => {
  const dir = newProject();
  const minor = PROTOCOL_MINOR + 1;
  const newer = { ...manifest('@lf/airtable'), protocolMinor: minor };
  writeLock(dir, { '@lf/airtable': { ...locked('@lf/airtable', BYTES_A), manifest: newer } });
  writeFolder(dir, '@lf/airtable', BYTES_A);
  writeFileSync(join(dir, 'lf-modules/@lf/airtable/lf-module.json'), JSON.stringify(newer));
  const run = lf(dir, 'check');
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      `lf.lock: @lf/airtable 0.14.0 needs adapter protocol 2.${minor}. This listen-fire speaks 2.0 to 2.${PROTOCOL_MINOR}. Upgrade listen-fire, or add an earlier version of @lf/airtable. (MODULE_PROTOCOL_UNSPOKEN)`,
    ),
    run.out,
  );
});
