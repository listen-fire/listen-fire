// The installed ocr module role-modules/ocr-gemini (ocr=@lf/gemini) through the real binary, added from
// a fake registry, named by lf.yaml's `core: { ocr: ... }` and connected to a fake Gemini API on
// loopback by the operator's base URL (built with `corepack pnpm build:component` in role-modules/ocr-gemini before the
// tests and never by them). A run reads a deck of screenshots compiled into a PDF (no text layer)
// through it. No request leaves this machine and no key is real.

import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, test } from 'node:test';

import pricing from '../../../../packages/anthropic/prices.json';
import { fakeGeminiApi, filePartOf, replyOf, type Fake } from '../../../../role-modules/ocr-gemini/__test__/fake_gemini_api';
import { companies, project } from './example';
import { geminiOcrModule, withRoleModules, type RoleModuleProject } from './role_module';
import { DECK, lfRun, readDeck, spent, withScanner } from './scanned_deck';

const READ_TEXT = 'ACME ROBOTICS, SERIES A: read through Gemini';
const KEY = 'test-key-not-real';
const PROMPT_TOKENS = 3000;
const ANSWER_TOKENS = 1200;
const price = pricing.prices['gemini/gemini-3.8-flash'];
const COST = Math.round(PROMPT_TOKENS * price.input + ANSWER_TOKENS * price.output);

const opened: Array<{ close(): Promise<void> | void }> = [];
after(async () => {
  await Promise.all(opened.map((o) => o.close()));
});

async function fakeGemini(): Promise<Fake> {
  const made = await fakeGeminiApi([replyOf({ text: READ_TEXT, usage: { prompt: PROMPT_TOKENS, candidates: ANSWER_TOKENS } })]);
  opened.push(made);
  return made;
}

async function geminiProject(baseUrl: string, settings: Record<string, string> = {}): Promise<RoleModuleProject> {
  const made = await withRoleModules(project(), [geminiOcrModule({ baseUrl, settings })]);
  opened.push(made);
  return made;
}

test("a scanned PDF's text reaches extract through ocr=@lf/gemini, and the run is charged for the read once", async () => {
  const gemini = await fakeGemini();
  const at = await geminiProject(gemini.url);
  withScanner(at.dir);
  readDeck(at.dir);
  const run = await lfRun(at.dir, at.env);
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(at.dir).includes(READ_TEXT), `${JSON.stringify(companies(at.dir))}\n${run.out}`);
  assert.equal(gemini.seen.length, 1, 'the module reached the address its install gave it, once');
  assert.equal(gemini.seen[0].path, '/v1beta/models/gemini-3.8-flash:generateContent');
  assert.equal(gemini.seen[0].headers['x-goog-api-key'], KEY);
  const sent = filePartOf(gemini.seen[0]);
  assert.equal(sent?.mimeType, 'application/pdf');
  assert.equal(sent?.data, DECK.toString('base64'));
  assert.deepEqual(spent(at.dir), [COST]);
  const stored = ['state.db', 'state.db-wal'].map((name) => join(at.dir, '.lf', name)).filter(existsSync).map((path) => readFileSync(path).toString('latin1')).join('');
  assert.ok(!stored.includes(KEY) && !run.out.includes(KEY), 'the key is in the run\'s text or what the state database holds, its traces among them');
});

test('a read Gemini billed and then stopped at the output ceiling leaves the file unreadable, and the run is charged what it cost', async () => {
  const gemini = await fakeGeminiApi([replyOf({ text: 'ACME', finish: 'MAX_TOKENS', usage: { prompt: PROMPT_TOKENS, candidates: ANSWER_TOKENS } })]);
  opened.push(gemini);
  const at = await geminiProject(gemini.url);
  withScanner(at.dir);
  readDeck(at.dir);
  const run = await lfRun(at.dir, at.env);
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(at.dir).includes('none'), `${JSON.stringify(companies(at.dir))}\n${run.out}`);
  assert.equal(gemini.seen.length, 1);
  assert.deepEqual(spent(at.dir), [COST]);
});

test('a file past the max_file_bytes of the install is refused before any request, and the run goes on without its text', async () => {
  const gemini = await fakeGemini();
  const at = await geminiProject(gemini.url, { max_file_bytes: String(DECK.length - 1) });
  withScanner(at.dir);
  readDeck(at.dir);
  const run = await lfRun(at.dir, at.env);
  assert.equal(run.code, 0, run.out);
  assert.ok(companies(at.dir).includes('none'), `${JSON.stringify(companies(at.dir))}\n${run.out}`);
  assert.equal(gemini.seen.length, 0, 'the fake was never asked');
  assert.deepEqual(spent(at.dir), [0]);
});

test('check and connect load the module and ask the API nothing', async () => {
  const gemini = await fakeGemini();
  const at = await geminiProject(gemini.url);
  const checked = await at.run('check');
  assert.equal(checked.code, 0, checked.out);
  const connected = await at.run('connect', 'ocr=@lf/gemini', '--yes', '--setting', `api_key=${KEY}`, '--setting', `base_url_override=${gemini.url}`);
  assert.equal(connected.code, 0, connected.out);
  assert.match(connected.out, /ocr=@lf\/gemini answered as an OCR module/);
  assert.equal(gemini.seen.length, 0, 'no read was made');
});

test('a setting that cannot be read fails connect by its name, before any read, and the API is asked nothing', async () => {
  const gemini = await fakeGemini();
  await assert.rejects(geminiProject(gemini.url, { max_output_tokens: 'many' }), /the max_output_tokens setting is "many", which is not a positive whole number/);
  assert.equal(gemini.seen.length, 0);
});
