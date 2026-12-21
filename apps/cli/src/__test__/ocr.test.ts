// The ocr slot through the real `listen-fire`, filled by a process module the host starts from an
// lf-external.yaml entry (the test module in ocr_module/): its conformance cases held against
// listen-fire's own client of the slot's module (`listen-fire --contract-ocr-slot`); and runs that read
// a deck of screenshots compiled into a PDF (no text layer): `File.read` and `extractOne` in a
// movement, a plugin's `ctx.ocr` through listen-fire's OCR door, each read's cost on the run; and the
// empty slot saying so.

import { after, before, describe, test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

import { OCR_METHODS } from 'engine-contracts/slots';
import { SlotClient, commonSlotCases, ocrSlotCases, scannedPdfOf, startModule, textImage, type StartedModule } from 'movement-engine/public/module-wire';

import { companies, lfCommand, project } from './example';
import { lfBinary } from './lf_bin';
import { PAGE_MICRODOLLARS, WATERMARK_SETTING, deckText, withOcrModule } from './ocr_module/project';
import { withAnthropicModels } from './role_module';

/** A project whose ocr slot is the test module, and the file it appends each read to. */
function ocrProject(env: Record<string, string> = {}): { dir: string; log: string } {
  const dir = project();
  const log = join(mkdtempSync(join(tmpdir(), 'lf-ocr-log-')), 'reads.jsonl');
  writeFileSync(log, '');
  withOcrModule(dir, { ACME_OCR_LOG: log, ...env });
  return { dir, log };
}

/** What the module was asked to read, in order. */
function reads(log: string): Array<{ contentType: string; bytes: string }> {
  return readFileSync(log, 'utf8')
    .split('\n')
    .filter((line) => line !== '')
    .map((line) => JSON.parse(line));
}

// ── Conformance through listen-fire's client ─────────────────────────────────────────

describe("listen-fire's client of a process module filling the ocr slot", () => {
  let started: StartedModule;
  before(async () => {
    started = await startModule(lfBinary(), ['--contract-ocr-slot', '--dir', ocrProject().dir]);
  });
  after(async () => {
    await started.close();
  });
  for (const conformance of [...commonSlotCases('ocr', OCR_METHODS), ...ocrSlotCases]) {
    test(conformance.name, async () => {
      await conformance.run(new SlotClient(started.address, {}));
    });
  }
});

// ── Runs that read a scanned deck ───────────────────────────────────────────

const DECK = scannedPdfOf([textImage(['ACME ROBOTICS']), textImage(['SERIES A'])]);

/** A plugin handing the run the scanned deck as a file (`scanner.scan()`),
 *  and one reading it itself through the host (`scanner.read()`, `ctx.ocr`). */
function withScanner(dir: string): void {
  mkdirSync(join(dir, 'externals/scanner'));
  writeFileSync(join(dir, 'externals/scanner/deck.pdf'), DECK);
  writeFileSync(join(dir, 'externals/scanner/lf-external.yaml'), 'name: scanner\nkind: plugin\nmodule: ./scanner.ts\n');
  const plugin = (name: string, output: string) =>
    `{ priced: false, signature: { name: '${name}', description: '${name} the deck.', params: [], dataDependency: 'none', additions: {}, effects: {}, output: ${output} } }`;
  writeFileSync(
    join(dir, 'externals/scanner/scanner.ts'),
    `const deck = require('node:fs').readFileSync(require('node:path').join(__dirname, 'deck.pdf'));
module.exports = {
  kind: 'plugin',
  name: '@acme/scanner',
  credentials: [],
  plugins: [${plugin('scan', "{ kind: 'value', type: { kind: 'file' } }")}, ${plugin('read', "{ kind: 'value', type: { kind: 'string' } }")}],
  create: (ctx: { ocr: { read(input: { bytes: Uint8Array; contentType: string; label: string }): Promise<{ text: string }> } }) => ({
    invokePlugin: async ({ name }: { name: string }) =>
      name === 'scan'
        ? { files: { value: { name: 'deck.pdf', contentType: 'application/pdf', base64: deck.toString('base64') } } }
        : { text: (await ctx.ocr.read({ bytes: deck, contentType: 'application/pdf', label: 'scanner.read' })).text },
  }),
};
`,
  );
}

function movement(dir: string, body: string, head = ''): void {
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(
    join(dir, 'movements/deck.mvt'),
    [
      'import { acme_crm } from adapters',
      'import { `@acme/scanner` as scanner } from plugins',
      'import { acme } from credentials',
      '',
      'crm = connect acme_crm using acme',
      head,
      'function read_deck(company: <crm-[:Company]->>) {',
      body,
      '}',
      '',
      'listen to crm-[:Company]-> fire read_deck',
      '',
    ].join('\n'),
  );
}

function lfRun(dir: string, env: Record<string, string>): Promise<{ code: number; out: string }> {
  return new Promise((done) => {
    const child = spawn(...lfCommand(['run', '--event', 'events/company_created.json']), { cwd: dir, env: { ...process.env, NODE_NO_WARNINGS: '1', ...env } });
    let out = '';
    child.stdout.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.stderr.on('data', (chunk: Buffer) => (out += chunk.toString()));
    child.on('close', (code) => done({ code: code ?? -1, out }));
  });
}

function spent(dir: string): number[] {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    return (db.prepare('select spent_microdollars as spent from run').all() as Array<{ spent: number }>).map((r) => r.spent).sort((a, b) => a - b);
  } finally {
    db.close();
  }
}

const OCR_TEXT = deckText(2);

test('listen-fire run: File.read of a deck of screenshots is read by the ocr slot, two pages at $0.0015 on the run', async () => {
  const { dir, log } = ocrProject();
  withScanner(dir);
  movement(dir, '  deck = scanner.scan()\n  write crm-[:Company]-> { Name: coalesce(File.read(deck), "none") }');
  const run = await lfRun(dir, {});
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(dir).includes(OCR_TEXT), `${JSON.stringify(companies(dir))}\n${run.out}`);
  const asked = reads(log);
  assert.equal(asked.length, 1, run.out);
  assert.equal(asked[0]?.contentType, 'application/pdf');
  assert.equal(Buffer.from(String(asked[0]?.bytes), 'base64').equals(DECK), true);
  assert.deepEqual(spent(dir), [2 * PAGE_MICRODOLLARS]);
});

test("listen-fire run: a setting kept in the project's secrets file reaches the process module filling the ocr slot", async () => {
  const { dir } = ocrProject();
  withScanner(dir);
  appendFileSync(join(dir, '.lf/secrets.yaml'), `\nacme_ocr:\n  external: acme_ocr\n  ${WATERMARK_SETTING}: from-the-secrets-file\n`);
  movement(dir, '  deck = scanner.scan()\n  write crm-[:Company]-> { Name: coalesce(File.read(deck), "none") }');
  const run = await lfRun(dir, {});
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(dir).includes(deckText(2, ' from-the-secrets-file')), `${JSON.stringify(companies(dir))}\n${run.out}`);
});

/** The Messages API the extraction asks, answering every call with `answer`. */
async function fakeAnthropic(answer: string): Promise<{ url: string; received: Array<Record<string, unknown>>; close(): Promise<void> }> {
  const received: Array<Record<string, unknown>> = [];
  const server = createServer((request, response) => {
    let raw = '';
    request.on('data', (chunk: Buffer) => (raw += chunk.toString()));
    request.on('end', () => {
      received.push(JSON.parse(raw));
      const events: Array<[string, object]> = [
        ['message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 10, output_tokens: 0 } } }],
        ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
        ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: answer } }],
        ['content_block_stop', { type: 'content_block_stop', index: 0 }],
        ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: 8 } }],
        ['message_stop', { type: 'message_stop' }],
      ];
      response.writeHead(200, { 'content-type': 'text/event-stream' });
      response.end(events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  return { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, received, close: () => new Promise((done) => server.close(() => done())) };
}

test('listen-fire run: extractOne over a deck of screenshots reads the text the ocr slot gave it', async () => {
  const anthropic = await fakeAnthropic(JSON.stringify({ record: { name: { value: "Acme Robotics", evidence: "ACME ROBOTICS" } } }));
  const { dir: base, log } = ocrProject({ ACME_OCR_TEXTS: JSON.stringify(['ACME ROBOTICS', 'SERIES A: $4,000,000']) });
  const at = await withAnthropicModels(base, { baseUrl: anthropic.url });
  try {
    const { dir } = at;
    withScanner(dir);
    movement(dir, '  deck = scanner.scan()\n  d = extractOne([deck], node D: "the company" { name: <text> "the company\'s name" })\n  write crm-[:Company]-> { Name: coalesce(d?.name, "none") }');
    const run = await lfRun(dir, at.env);
    assert.equal(run.code, 0, run.out);
    assert.equal(reads(log).length, 1, run.out);
    assert.match(JSON.stringify(anthropic.received[0]), /ACME ROBOTICS[\s\S]*SERIES A: \$4,000,000/);
    assert.ok(companies(dir).includes('Acme Robotics'), `${JSON.stringify(companies(dir))}\n${run.out}`);
    const [total = 0] = spent(dir);
    assert.ok(total > 2 * PAGE_MICRODOLLARS, `the run spent the read's ${2 * PAGE_MICRODOLLARS} microdollars and the model call's: ${total}`);
  } finally {
    await anthropic.close();
    await at.close();
  }
});

test("listen-fire run: a plugin reads a scanned PDF through listen-fire's OCR door (ctx.ocr), the read charged to the run", async () => {
  const { dir } = ocrProject();
  withScanner(dir);
  movement(dir, '  write crm-[:Company]-> { Name: scanner.read() }');
  const run = await lfRun(dir, {});
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(dir).includes(OCR_TEXT), `${JSON.stringify(companies(dir))}\n${run.out}`);
  assert.deepEqual(spent(dir), [2 * PAGE_MICRODOLLARS]);
});

test('listen-fire run: with the ocr slot empty, a scanned deck has no text and the run says why', async () => {
  const dir = project();
  withScanner(dir);
  movement(dir, '  deck = scanner.scan()\n  write crm-[:Company]-> { Name: coalesce(File.read(deck), "none") }');
  const run = await lfRun(dir, {});
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(dir).includes('none'), `${JSON.stringify(companies(dir))}\n${run.out}`);
  const door = project();
  withScanner(door);
  movement(door, '  write crm-[:Company]-> { Name: scanner.read() }');
  const refused = await lfRun(door, {});
  assert.match(refused.out, /the ocr slot is empty/);
});
