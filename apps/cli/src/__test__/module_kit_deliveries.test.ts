// The module test kit's wire pieces for deliveries, through `listen-fire modules test` and the real `listen-fire run --webhook --json`: a delivery the
// module's fake makes (sent to the address the module is lent), a delivery the module must refuse (judged by the door's status and code), and a write that
// lands in the module's state (judged by the state before and after). The fixture module (kit_delivery_module/) is a component, since only a component keeps state.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { lf } from './interactive';

const FIXTURE = resolve(__dirname, 'kit_delivery_module');

const work = mkdtempSync(join(tmpdir(), 'lf-kit-deliveries-'));
const env = { LF_CACHE_DIR: join(work, 'cache') };
after(() => rmSync(work, { recursive: true, force: true }));

const wasm = execFileSync(process.execPath, [join(FIXTURE, 'build.mjs')], { encoding: 'utf8' }).trim();

type KitBlock = { stateWrites?: string[]; deliveries: { programs: Record<string, Record<string, unknown>>; refused: Record<string, Record<string, unknown>> } };

/** A copy of the fixture with `lf.kit` changed by `change`, so the kit's report lands beside the copy. */
function copyWith(name: string, change: (kit: KitBlock) => void = () => {}): string {
  const dir = join(work, name);
  mkdirSync(dir);
  const manifest: { lf: { kit: KitBlock } } = JSON.parse(readFileSync(join(FIXTURE, 'package.json'), 'utf8'));
  change(manifest.lf.kit);
  writeFileSync(join(dir, 'package.json'), JSON.stringify(manifest));
  copyFileSync(wasm, join(dir, 'kitdelivery.wasm'));
  copyFileSync(join(FIXTURE, 'fake.cjs'), join(dir, 'fake.cjs'));
  cpSync(join(FIXTURE, 'kit-writes'), join(dir, 'kit-writes'), { recursive: true });
  return dir;
}

async function tested(folder: string): Promise<{ code: number; out: string }> {
  return lf(work, ['modules', 'test', folder], { env }).done;
}

interface Report {
  refusedDeliveries?: Array<{ name: string; ok: boolean; failures: string[]; note: string | null }>;
  passes: Array<{ pass: string; programs: Array<{ program: string; startedBy: string; ok: boolean | null }> }>;
}

test('a delivery the fake makes, one the door refuses for its signature, and a write that lands in the module state all pass, each judged', { timeout: 5 * 60_000 }, async () => {
  const dir = copyWith('all-pass');
  const { code, out } = await tested(dir);
  assert.equal(code, 0, out);
  assert.match(out, /refused deliveries\s+1 of 1 refused as expected/);
  assert.match(out, /no failures\./);
  const report: Report = JSON.parse(readFileSync(join(dir, 'kit-report.json'), 'utf8'));
  // The delivery was made for the proxy's address and was taken: the program it starts ran, started by it, in every pass.
  assert.deepEqual(report.passes[0]?.programs.map((p) => [p.program, p.startedBy]), [['kit_reads', 'hand'], ['reply', 'delivery']]);
  assert.ok(report.passes.every((pass) => pass.programs.every((p) => p.ok !== false)), JSON.stringify(report.passes));
  // The door said 401 and its code, which the kit read from `run --webhook --json`.
  assert.deepEqual(report.refusedDeliveries, [{ name: 'bad_signature', ok: true, failures: [], note: 'refused (401 signature_invalid)' }]);
});

test('a refusal for another code than the declaration expects fails, with the code that came back', { timeout: 5 * 60_000 }, async () => {
  const dir = copyWith('another-code', (kit) => {
    kit.deliveries.refused['bad_signature'] = { fakeMakes: 'bad_signature', expect: 'payload_mismatch' };
  });
  const { code, out } = await tested(dir);
  assert.equal(code, 1, out);
  assert.match(out, /the door refused the delivery with the code signature_invalid \(401\), and the declaration expects payload_mismatch/);
});

test('a write that says it wrote, and left the module state as it was, fails', { timeout: 5 * 60_000 }, async () => {
  const dir = copyWith('no-state', (kit) => {
    kit.deliveries.programs['reply'] = { fakeMakes: 'signed_nostate' };
  });
  const { code, out } = await tested(dir);
  assert.equal(code, 1, out);
  assert.match(out, /the run says it wrote, but the module's state did not change/);
});

test('a write declared in stateWrites that is not in it is judged as a write to the vendor, which the module never sends', { timeout: 5 * 60_000 }, async () => {
  const dir = copyWith('not-declared', (kit) => {
    delete kit.stateWrites;
  });
  const { code, out } = await tested(dir);
  assert.equal(code, 1, out);
  assert.match(out, /the run says it wrote, but no write reached the vendor/);
});
