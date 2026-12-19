// An installed module that fills the ocr role, through the real binary: ocr=@acme/reading (the kit's
// fixture, packages/module-kit/__test__/fixtures/role-echoes, built with `node build.mjs ocr-reading`
// before the tests and never by them) added from a fake registry, named by lf.yaml's `core: { ocr: ... }`
// and connected to a fake reader on loopback by the operator's base URL. A run reads a deck of
// screenshots compiled into a PDF (no text layer) through it, the read's cost on the run; a file past
// LF_ROLE_FILE_MAX_BYTES is refused before the module is asked; `check` loads the module and asks it
// nothing. No request leaves this machine.

import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { resolve } from 'node:path';
import { after, test } from 'node:test';

import { companies, project } from './example';
import { withRoleModules, type RoleModule, type RoleModuleProject } from './role_module';
import { DECK, lfRun, readDeck, spent, withScanner } from './scanned_deck';

const FIXTURE = resolve(__dirname, '../../../../packages/module-kit/__test__/fixtures/role-echoes/ocr-reading.wasm');
const READ_TEXT = 'ACME ROBOTICS, SERIES A: read by an installed module';

const opened: Array<{ close(): Promise<void> | void }> = [];
after(async () => {
  await Promise.all(opened.map((o) => o.close()));
});

interface Reading {
  url: string;
  received: Array<Record<string, unknown>>;
}

/** A reader the fixture module reaches at its base URL: it answers `POST /read` with `READ_TEXT`. */
async function fakeReader(): Promise<Reading> {
  const received: Array<Record<string, unknown>> = [];
  const server = createServer((request, response) => {
    let raw = '';
    request.on('data', (chunk: Buffer) => (raw += chunk.toString()));
    request.on('end', () => {
      received.push({ path: request.url, ...JSON.parse(raw) });
      response.writeHead(200, { 'content-type': 'application/json' });
      response.end(JSON.stringify({ text: READ_TEXT }));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  opened.push({ close: () => void server.close() });
  return { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, received };
}

function readingModule(baseUrl: string | undefined): RoleModule {
  assert.ok(existsSync(FIXTURE), `${FIXTURE} is not built: run node packages/module-kit/__test__/fixtures/role-echoes/build.mjs ocr-reading`);
  const manifest = { name: '@acme/reading', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'ocr', capabilities: [] };
  return { wasm: FIXTURE, written: 'ocr=@acme/reading', manifest, settings: baseUrl === undefined ? {} : { base_url_override: baseUrl } };
}

async function readingProject(baseUrl: string | undefined): Promise<RoleModuleProject> {
  const made = await withRoleModules(project(), [readingModule(baseUrl)]);
  opened.push(made);
  return made;
}

test("a scanned PDF's text reaches the run through ocr=@acme/reading, two pages at $0.001 on the run", async () => {
  const reader = await fakeReader();
  const at = await readingProject(reader.url);
  withScanner(at.dir);
  readDeck(at.dir);
  const run = await lfRun(at.dir, at.env);
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(at.dir).includes(READ_TEXT), `${JSON.stringify(companies(at.dir))}\n${run.out}`);
  assert.equal(reader.received.length, 1, 'the module reached the address its install gave it, once');
  assert.deepEqual([reader.received[0]?.path, reader.received[0]?.contentType, reader.received[0]?.pages, reader.received[0]?.size], ['/read', 'application/pdf', 2, DECK.length]);
  assert.deepEqual(spent(at.dir), [2000]);
});

test('a file past LF_ROLE_FILE_MAX_BYTES is refused before the module is asked, and a file of exactly the cap is read', async () => {
  const reader = await fakeReader();
  const at = await readingProject(reader.url);
  withScanner(at.dir);
  readDeck(at.dir);
  const run = await lfRun(at.dir, { ...at.env, LF_ROLE_FILE_MAX_BYTES: String(DECK.length - 1) });
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(at.dir).includes('none'), `${JSON.stringify(companies(at.dir))}\n${run.out}`);
  assert.equal(reader.received.length, 0, 'the module was never asked');
  assert.deepEqual(spent(at.dir), [0]);
  const runId = /run ([0-9a-f-]{36})/.exec(run.out)?.[1];
  const shown = await at.run('runs', 'show', runId ?? '');
  // The run records the refusal's text on the read's trace line, not its code.
  assert.ok(shown.out.includes(`unreadable "extraction_failed", detail "no text layer; deck.pdf is ${DECK.length} bytes; a role module is sent at most ${DECK.length - 1} (LF_ROLE_FILE_MAX_BYTES)"`), shown.out);
  // A project of its own: the run above already wrote its row.
  const exact = await readingProject(reader.url);
  withScanner(exact.dir);
  readDeck(exact.dir);
  const fits = await lfRun(exact.dir, { ...exact.env, LF_ROLE_FILE_MAX_BYTES: String(DECK.length) });
  assert.equal(fits.code, 0, fits.out);
  assert.ok(companies(exact.dir).includes(READ_TEXT), `${JSON.stringify(companies(exact.dir))}\n${fits.out}`);
  assert.equal(reader.received.length, 1, 'a file of exactly the cap is sent');
});

test('a LF_ROLE_FILE_MAX_BYTES that is not a positive whole number stops the start by its name', async () => {
  const at = await readingProject(undefined);
  for (const bad of ['0', 'ten', '-1', '1.5']) {
    const run = await lfRun(at.dir, { ...at.env, LF_ROLE_FILE_MAX_BYTES: bad });
    assert.notEqual(run.code, 0, run.out);
    assert.match(run.out, new RegExp(`LF_ROLE_FILE_MAX_BYTES="${bad.replace('.', '\\.')}" is not a positive whole number`), run.out);
  }
  const empty = await lfRun(at.dir, { ...at.env, LF_ROLE_FILE_MAX_BYTES: '' });
  assert.equal(empty.code, 0, `an empty value is the default: ${empty.out}`);
});

test('check and connect of a project naming an installed ocr module load it and ask it no read', async () => {
  const reader = await fakeReader();
  const at = await readingProject(reader.url);
  const checked = await at.run('check');
  assert.equal(checked.code, 0, checked.out);
  const connected = await at.run('connect', 'ocr=@acme/reading', '--yes', '--setting', `base_url_override=${reader.url}`);
  assert.equal(connected.code, 0, connected.out);
  assert.match(connected.out, /ocr=@acme\/reading answered as an OCR module/);
  assert.equal(reader.received.length, 0, 'no read was made');
});
