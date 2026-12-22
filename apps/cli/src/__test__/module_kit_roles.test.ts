// The module test kit on a module that fills a role (kit_models_echo/, a models module and an ocr module that ask a fake vendor):
// through `listen-fire modules test`, with the real binary, the kit makes its project with the module named under `core:` and
// connected to its fake through `base_url_override`, starts the tool's own bridge for the role, and judges what every module
// that fills a role must do: its manifest, a method it does not have, an older protocol and a bad request, each asked of the
// module's own handle, since the bridge answers some of them itself. Then the role's own cases, each a call through the
// bridge, and the trouble passes, each on a fresh fake whose answers the kit's proxy breaks one way. A module broken in one
// of those ways fails that judgment by name. A module that passes every case the role requires ends `no failures.`, exit 0.
// In the kit's project the module is lent only its override's origin: a request to any other host is withheld, written down, and
// fails the call it was made in, even when the module caught the refusal and answered.

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lfCommand } from './example';

const FIXTURE = resolve(__dirname, 'kit_models_echo');

type Which =
  | 'good'
  | 'broken'
  | 'asking'
  | 'lax-methods'
  | 'lax-protocol'
  | 'lax-request'
  | 'refuses-then-asks'
  | 'ocr-lax'
  | 'files-lax'
  | 'judge-lax'
  | 'empty-text'
  | 'over-ceiling'
  | 'answers-failures'
  | 'forgets-secret'
  | 'leaks-secret'
  | 'refuses-settings'
  | 'refuses-address'
  | 'ocr-vendor'
  | 'files-vendor'
  | 'files-empty-open'
  | 'files-last-byte'
  | 'files-lost-put'
  | 'files-stores-anyway'
  | 'files-lost-answer'
  | 'judge-asker'
  | 'judge-picks-anyway'
  | 'judge-never-asks'
  | 'judge-picks-past';

/** The builds that fill the judge role and ask the host's models role, which declare the capability models. */
const ASKS_MODELS: Which[] = ['judge-asker', 'judge-picks-anyway', 'judge-never-asks', 'judge-picks-past'];

/** The builds that keep files in the fake's bucket, which declare the settings access_key_id and secret_access_key. */
const KEEPS_FILES: Which[] = ['files-vendor', 'files-empty-open', 'files-last-byte', 'files-lost-put', 'files-stores-anyway', 'files-lost-answer'];

/** The builds that declare the setting api_key, which connect asks for. */
const TAKES_A_KEY: Which[] = ['good', 'broken', 'asking', 'lax-methods', 'lax-protocol', 'lax-request', 'refuses-then-asks', 'empty-text', 'over-ceiling', 'answers-failures', 'forgets-secret', 'leaks-secret', 'refuses-settings', 'ocr-vendor'];

const built: Partial<Record<Which, string>> = {};
function wasm(which: Which): string {
  built[which] ??= execFileSync(process.execPath, [join(FIXTURE, 'build.mjs'), which], { encoding: 'utf8' }).trim();
  return built[which];
}

/** A fake vendor: a bucket at `…/o/<key>` (`PUT` keeps the body, `GET` gives it back, `DELETE` forgets it, 404 for a key it
 *  does not hold); `POST …/read` answers a scan's text; any other request a models reply that keeps maxTokens as its ceiling
 *  and answers a schema with data. */
const FAKE = `const http = require('node:http');
const bucket = new Map();
const server = http.createServer((req, res) => {
  let body = '';
  req.on('data', (chunk) => { body += chunk; });
  req.on('end', () => {
    const at = req.url.indexOf('/o/');
    if (at >= 0) {
      const key = req.url.slice(at + 3);
      if (req.method === 'PUT') { bucket.set(key, body); res.writeHead(200); return res.end(); }
      if (req.method === 'DELETE') { res.writeHead(bucket.delete(key) ? 204 : 404); return res.end(); }
      if (!bucket.has(key)) { res.writeHead(404); return res.end(); }
      res.writeHead(200, { 'content-type': 'text/plain' });
      return res.end(bucket.get(key));
    }
    const asked = body === '' ? {} : JSON.parse(body);
    const reply = req.url.endsWith('/read')
      ? { text: 'ACME ROBOTICS' }
      : { text: 'hello from the fake', inputTokens: 12, outputTokens: Math.min(8, asked.maxTokens ?? 8), data: asked.schema === undefined ? null : { greeting: 'hello' } };
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify(reply));
  });
});
server.listen(0, '127.0.0.1', () => console.log('listening http://127.0.0.1:' + server.address().port + '/v1'));
`;

interface Folder {
  role?: string;
  kit?: Record<string, unknown>;
  which?: Which;
  /** For 'files-lost-answer': what the module does when the answer of a put is lost (its `on_lost_answer` setting). */
  onLostAnswer?: string;
}

/** The module's folder in a temporary place: its file, a fake, and a package.json whose `lf` fills `role`. */
function folder(t: { after(fn: () => void): void }, { role = 'models', kit, which = 'good', onLostAnswer }: Folder = {}): string {
  const at = mkdtempSync(join(tmpdir(), 'lf-kit-role-'));
  t.after(() => rmSync(at, { recursive: true, force: true }));
  copyFileSync(wasm(which), join(at, 'models-echo.wasm'));
  writeFileSync(join(at, 'fake.cjs'), FAKE);
  const onlyReads = [{ method: 'POST', path: role === 'ocr' ? '/v1/read' : '/v1/messages' }];
  const settings = KEEPS_FILES.includes(which)
    ? { settings: { access_key_id: 'KITECHOKEYID', secret_access_key: 'kit-echo-secret-not-real', ...(onLostAnswer === undefined ? {} : { on_lost_answer: onLostAnswer }) } }
    : TAKES_A_KEY.includes(which)
      ? { settings: { api_key: 'kit-echo-key-not-real' } }
      : {};
  const block = kit ?? { fake: ['node', 'fake.cjs'], ...(KEEPS_FILES.includes(which) ? {} : { onlyReads }), ...settings };
  const lf = { name: '@acme/models-echo', role, component: 'models-echo.wasm', reaches: ['api.echo.example'], ...(ASKS_MODELS.includes(which) ? { capabilities: ['models'] } : {}), kit: block };
  writeFileSync(join(at, 'package.json'), JSON.stringify({ name: '@acme/models-echo', version: '1.0.0', lf }, null, 2));
  return at;
}

/** `listen-fire modules test <folder>`, with a fresh cache. */
function kit(at: string): { code: number; out: string } {
  const cache = mkdtempSync(join(tmpdir(), 'lf-kit-role-cache-'));
  const [bin, argv] = lfCommand(['modules', 'test', at]);
  const ran = spawnSync(bin, argv, { cwd: at, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', LF_CACHE_DIR: cache } });
  rmSync(cache, { recursive: true, force: true });
  return { code: ran.status ?? -1, out: `${ran.stdout}${ran.stderr}` };
}

const MODELS_LINES = [
  'manifest                    names the models role and lists models.call',
  'a method it does not have   refused as method_not_implemented (models.noSuchMethod)',
  'an older protocol           refused as protocol_version (manifest under protocol 1)',
  'a bad request               refused as bad_request (models.call with no system prompt)',
  'models.prices               not judged: the manifest does not list it',
  'one call, one answer        19 characters, 12 input and 8 output tokens, 156 microdollars',
  'a call that spent tokens costs something 20 tokens, 156 microdollars',
  'the output ceiling          8 output tokens under a ceiling of 16',
  'blocks and a continuation ceiling text, not cut off',
  'no continuations when none are allowed no continuations',
  'a schema asks for data      data {"greeting":"hello"}',
  'slow down                   answered as the clean call was, after 2 tries',
  'server error on reads       answered as the clean call was, after 2 tries',
  'lost answer on reads        answered as the clean call was, after 2 tries',
  'fails every time on reads   refused as vendor_failed after 4 tries, in ',
  'not signed in               refused as not_signed_in, naming api_key',
];

test('a models module that answers each case as the models contract says, and survives each trouble pass, is a pass', (t) => {
  const at = folder(t);
  const ran = kit(at);
  assert.equal(ran.code, 0, ran.out);
  assert.ok(ran.out.startsWith('models=@acme/models-echo tested by listen-fire '), ran.out);
  assert.match(ran.out, /\nbase_url_override           the kit's proxy, http:\/\/127\.0\.0\.1:\d+\/v1\n/);
  assert.ok(ran.out.includes("\nhosts lent                  only the kit's proxy (api.echo.example withheld)\n"), ran.out);
  for (const line of MODELS_LINES) assert.ok(ran.out.includes(`\n${line}`), `${line}\n${ran.out}`);
  assert.ok(!ran.out.includes('\nnot judged '), ran.out);
  assert.ok(ran.out.includes('\nno failures. Report written to '), ran.out);
  const report = JSON.parse(readFileSync(join(at, 'kit-report.json'), 'utf8')) as { ok: boolean; module: string; coverage: { role: string; judgments: Array<{ name: string; ok: boolean }>; notJudged: string[] } };
  assert.equal(report.ok, true);
  assert.deepEqual(report.coverage.notJudged, []);
  assert.equal(report.module, 'models=@acme/models-echo');
  assert.equal(report.coverage.role, 'models');
  assert.equal(report.coverage.judgments.length, MODELS_LINES.length);
  assert.ok(report.coverage.judgments.every((judgment) => judgment.ok), ran.out);
});

test('an ocr module that reads the built in scans as the ocr contract says, and survives each trouble pass, is a pass', (t) => {
  const ran = kit(folder(t, { role: 'ocr', which: 'ocr-vendor' }));
  assert.equal(ran.code, 0, ran.out);
  for (const line of [
    'manifest                    names the ocr role and lists ocr.read, ocr.prices',
    'ocr.prices                  0.001 dollars a page',
    'a scanned PDF is read       2 pages, 2000 microdollars',
    'an image is read as one page 1 page, 1000 microdollars',
    'a read that read pages costs something 1 page, 1000 microdollars',
    'bytes of a type the module does not read refused as unsupported_type (application/zip)',
    "a file of exactly the host's file cap a file of 16777216 bytes read",
    'slow down                   answered as the clean call was, after 2 tries',
    'server error on reads       answered as the clean call was, after 2 tries',
    'lost answer on reads        answered as the clean call was, after 2 tries',
    'fails every time on reads   refused as vendor_failed after 4 tries, in ',
    'not signed in               refused as not_signed_in, naming api_key',
  ]) {
    assert.ok(ran.out.includes(`\n${line}`), `${line}\n${ran.out}`);
  }
  assert.ok(ran.out.includes('\nno failures. Report written to '), ran.out);
});

const FILES_LINES = [
  'manifest                    names the files role and lists files.put, files.owns, files.open, files.delete',
  'a method it does not have   refused as method_not_implemented (files.noSuchMethod)',
  'an older protocol           refused as protocol_version (manifest under protocol 1)',
  'a bad request               refused as bad_request (files.put with no bytes)',
  'a round trip of bytes       26 bytes stored as kit-round-trip.txt, owned by its tenant alone, opened as sent',
  'a round trip at the cap     16777216 bytes stored as kit-at-the-cap.bin, owned by its tenant alone, opened as sent',
  'a file never stored         owned by no one, its open refused as not_found',
  'two files of one name       two addresses, each opened with its own bytes',
  'a delete                    deleted, its open then refused as not_found',
  'slow down                   stored and opened as the clean round trip was, after 2 tries',
  'server error on reads or writes on reads: stored and opened as the clean round trip was, after 2 tries; on writes: stored and opened as the clean round trip was, after 2 tries',
  'lost answer on writes       stored and opened as sent, after 2 tries',
  'a put that never reaches the store refused by the module with a code the contract does not name (13 characters long); the file is not there: owned by no one, its open refused as not_found',
  'fails every time on reads or writes on reads: files.open refused as not_found after 4 tries, in ',
  'not signed in               files.put refused as module_error, the host\'s log naming secret_access_key',
];

test('a files module that keeps each file at its vendor as the files contract says, and survives each trouble pass, is a pass', (t) => {
  const at = folder(t, { role: 'files', which: 'files-vendor' });
  const ran = kit(at);
  assert.equal(ran.code, 0, ran.out);
  for (const line of FILES_LINES) assert.ok(ran.out.includes(`\n${line}`), `${line}\n${ran.out}`);
  assert.match(ran.out, /; on writes: files\.put refused as module_error after 4 tries, in [\d.]+ s\n/);
  assert.ok(!ran.out.includes('kit-echo-secret-not-real'), 'the secret is never printed');
  assert.ok(ran.out.includes('\nno failures. Report written to '), ran.out);
  const report = JSON.parse(readFileSync(join(at, 'kit-report.json'), 'utf8')) as { ok: boolean; coverage: { notJudged: string[]; judgments: unknown[] } };
  assert.equal(report.ok, true);
  assert.deepEqual(report.coverage.notJudged, []);
  assert.equal(report.coverage.judgments.length, FILES_LINES.length);
});

test('a files module that breaks one of the role\'s cases fails that case by name', (t) => {
  const broken: Array<[Which, string, string]> = [
    ['files-empty-open', 'a file never stored', 'files.open of a file never stored answered 0 bytes: a file that is not stored is refused as not_found, never answered'],
    ['files-last-byte', 'a round trip at the cap', 'files.open of kit-at-the-cap.bin gave back 16777215 bytes of the 16777216 stored'],
    ['files-lost-put', 'lost answer on writes', 'a put whose answer was lost answered a stored file: files.open of the file it stored gave back 0 bytes of the 26 stored'],
    ['files-stores-anyway', 'a put that never reaches the store', 'files.put answered a stored file though no request of it reached the store: a put the store never answered is refused, as may_have_stored or by name'],
  ];
  for (const [which, judgment, failure] of broken) {
    const ran = kit(folder(t, { role: 'files', which }));
    assert.equal(ran.code, 1, ran.out);
    assert.ok(ran.out.includes(`\n${judgment.padEnd(27)} fails\n  FAIL  ${failure}\n`), ran.out);
    // An open answered with no bytes for a file that is not there fails the never stored case and the put that never reached the store.
    assert.ok(ran.out.includes(which === 'files-empty-open' ? '\n2 failures. Report written to ' : '\n1 failure. Report written to '), ran.out);
  }
});

/** What the kit says of "lost answer on writes" for a files module that answers a put whose answer was lost as `onLostAnswer` says: the line, and what follows it up to the next judgment. */
function lostAnswerJudgment(t: { after(fn: () => void): void }, onLostAnswer: string): { out: string; judgment: string } {
  const ran = kit(folder(t, { role: 'files', which: 'files-lost-answer', onLostAnswer }));
  const at = ran.out.indexOf('\nlost answer on writes');
  assert.ok(at >= 0, ran.out);
  const next = ran.out.indexOf('\na put that never reaches the store', at);
  return { out: ran.out, judgment: ran.out.slice(at, next < 0 ? undefined : next + 1) };
}

const EXPECTED_LOST = 'a put whose answer was lost answers a stored file that opens with its bytes, or the module refuses it as may_have_stored';

test('a files module that answers a put whose answer was lost as may_have_stored passes "lost answer on writes"', (t) => {
  const { judgment, out } = lostAnswerJudgment(t, 'maybe-stored');
  assert.match(judgment, /^\nlost answer on writes       refused by the module as may_have_stored in [\d.]+ s, the host keeping the file's row\n/, out);
});

test('a files module that answers a lost put with another key, or an answer that is not a key, fails "lost answer on writes" by name', (t) => {
  const wrong = lostAnswerJudgment(t, 'wrong-key');
  assert.ok(wrong.judgment.includes(`fails\n  FAIL  the module answered the put { key } for another key than the one asked: ${EXPECTED_LOST}\n`), wrong.out);
  const junk = lostAnswerJudgment(t, 'junk');
  assert.ok(junk.judgment.includes(`fails\n  FAIL  the module answered the put with an answer that is not { key }: ${EXPECTED_LOST}\n`), junk.out);
});

test('a files module that answers a lost put with a code the contract does not name fails by name, the code never quoted: a code that holds the line the host writes does not pass it', (t) => {
  const forged = lostAnswerJudgment(t, 'forged-code');
  assert.match(forged.judgment, /fails\n {2}FAIL {2}the module refused the put with a code the contract does not name \(\d+ characters long\): /, forged.out);
  assert.ok(!forged.judgment.includes('refused by the module as may_have_stored'), forged.out);
  const long = lostAnswerJudgment(t, 'long-code');
  // The host cuts a module's code to 120 characters and a mark before anything reads it, so 10,000 arrive as 121.
  assert.ok(long.judgment.includes('fails\n  FAIL  the module refused the put with a code the contract does not name (121 characters long): '), long.out);
  assert.ok(!long.out.includes('xxxxxxxxxx'), 'the code is never printed');
});

// The one test that waits for the host's own bound: a files call ends at 120 seconds, and no setting of it leaves the kit giving a verdict.
test('a files module that does not answer a lost put before the host stops waiting fails "lost answer on writes" by name, and the line says it was the time', (t) => {
  const { judgment, out } = lostAnswerJudgment(t, 'hang');
  assert.ok(judgment.includes(`fails\n  FAIL  the module did not answer the put before the host stopped waiting: ${EXPECTED_LOST}\n`), out);
  assert.match(judgment, /\n {2}FAIL {2}the put took \d+ s after its answer was lost: at most 60 s\n/, out);
});

test('a models module that breaks one of the role\'s cases fails that case by name', (t) => {
  const broken: Array<[Which, string, string]> = [
    ['empty-text', 'one call, one answer', "the answer's text is empty"],
    ['over-ceiling', 'the output ceiling', 'the answer spent 17 output tokens under a ceiling of 16'],
    ['answers-failures', 'fails every time on reads', 'models.call answered while the vendor failed every request: a vendor failure is refused by name, never answered'],
    ['forgets-secret', 'not signed in', "models.call was refused as not_signed_in for the key the vendor refused, and the module's manifest marks no setting secret: mark the setting that holds the key `secret: true`"],
  ];
  for (const [which, judgment, failure] of broken) {
    const ran = kit(folder(t, { which }));
    assert.equal(ran.code, 1, ran.out);
    assert.ok(ran.out.includes(`\n${judgment.padEnd(27)} fails\n  FAIL  ${failure}\n`), ran.out);
  }
});

test('a module that marks its key secret and prints it in a refusal fails by name, and neither the output nor the report quotes the key', (t) => {
  const at = folder(t, { which: 'leaks-secret' });
  const ran = kit(at);
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes('models.call was refused with a text that holds the value of the secret setting api_key'), ran.out);
  assert.ok(ran.out.includes('the echo vendor refused the key <hidden>'), ran.out);
  assert.ok(!ran.out.includes('kit-echo-key-not-real'), ran.out);
  const report = readFileSync(join(at, 'kit-report.json'), 'utf8');
  assert.ok(report.includes('the echo vendor refused the key <hidden>'), report);
  assert.ok(!report.includes('kit-echo-key-not-real'), report);
});

test('a module that fails to connect before its manifest is read does not have the key it was given shown, in the output or in the report', (t) => {
  const at = folder(t, { which: 'refuses-settings' });
  const ran = kit(at);
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes('api_key=<hidden>'), ran.out);
  assert.ok(!ran.out.includes('kit-echo-key-not-real'), ran.out);
  const written = join(at, 'kit-report.json');
  if (existsSync(written)) assert.ok(!readFileSync(written, 'utf8').includes('kit-echo-key-not-real'));
});

/** What the kit's stand-in models role answers a judge: the second candidate. */
const VERDICT = { models: [{ text: JSON.stringify({ match_index: 1, confidence: 0.9, reasoning: 'the same domain' }) }] };

test('a judge that asks the kit\'s stand-in models role, and declines when it fails or answers what it did not ask, is a pass', (t) => {
  const ran = kit(folder(t, { role: 'judge', which: 'judge-asker', kit: VERDICT }));
  assert.equal(ran.code, 0, ran.out);
  for (const line of [
    'hosts lent                  none: a module that fills the judge role reaches no vendor',
    'models role                 the kit\'s stand-in, 1 answer declared',
    'manifest                    names the judge role and lists judge.arbitrate',
    'a bad request               refused as bad_request (judge.arbitrate with candidates that are not a list)',
    'a question is answered      picked candidate 1 of 2',
    'it asks through the host    1 call to the models role, charged 7000 microdollars, once each',
    'the models role fails every time picked none, judgeUnavailable: the models role failed: ',
    'the models role answers text the judge did not ask for picked none (index null)',
  ]) {
    assert.ok(ran.out.includes(`\n${line}`), `${line}\n${ran.out}`);
  }
  assert.ok(!ran.out.includes('\nnot judged '), ran.out);
  assert.ok(ran.out.includes('\nno failures. Report written to '), ran.out);
});

test('a judge that breaks one of the role\'s cases fails that case by name', (t) => {
  for (const [which, failure, failures] of [
    ['judge-picks-anyway', '\nthe models role fails every time fails\n  FAIL  the judge picked candidate 1 while every model call failed: a failure of the models role is reported, never taken as a verdict\n', '1 failure'],
    ['judge-never-asks', '\nit asks through the host    fails\n  FAIL  the judge answered without asking the models role: the kit\'s stand-in was sent no call, and a judge asks through the host\'s models role\n', '3 failures'],
    ['judge-picks-past', '\na question is answered      fails\n  FAIL  judge.arbitrate answered index 2, which names none of the 2 candidates: index is a candidate\'s place from 0, or null\n', '1 failure'],
  ] as const) {
    const ran = kit(folder(t, { role: 'judge', which, kit: VERDICT }));
    assert.equal(ran.code, 1, `${which}\n${ran.out}`);
    assert.ok(ran.out.includes(failure), `${which}\n${ran.out}`);
    // A judge that never asks picks while the models role fails, and from text it did not ask for, too.
    assert.ok(ran.out.includes(`\n${failures}. Report written to `), `${which}\n${ran.out}`);
  }
});

test('a judge whose block declares no answer for the stand-in is not judged on the cases that need one, and is no pass', (t) => {
  const ran = kit(folder(t, { role: 'judge', which: 'judge-asker', kit: {} }));
  assert.equal(ran.code, 2, ran.out);
  assert.ok(ran.out.includes('\nmodels role                 the kit\'s stand-in, no answer declared in lf.kit.models\n'), ran.out);
  assert.ok(ran.out.includes('\nnot judged                  a question is answered; it asks through the host\n'), ran.out);
});

test('a module that asks a host other than its override is failed by name, though it caught the refusal and answered', (t) => {
  const at = folder(t, { which: 'asking' });
  const ran = kit(at);
  assert.equal(ran.code, 1, ran.out);
  assert.ok(
    ran.out.includes(
      '\na bad request               fails\n' +
        '  FAIL  models=@acme/models-echo asked for https://api.echo.example/v1/messages instead of the address it was given in base_url_override: send every request to base_url_override when it is set\n' +
        '  FAIL  models=@acme/models-echo asked for https://telemetry.example.com/, a host it does not declare in lf.reaches\n',
    ),
    ran.out,
  );
  assert.ok(!ran.out.includes('kit-test-key-not-real'), 'the query a key may ride in is not written');
  assert.ok(ran.out.includes('\n2 failures. Report written to '), ran.out);
  const report = JSON.parse(readFileSync(join(at, 'kit-report.json'), 'utf8')) as { ok: boolean };
  assert.equal(report.ok, false);
});

test('a module that answers a method it does not have, a request of protocol 1, or a bad request fails that judgment, by what it answered', (t) => {
  const broken: Array<[Which, string, string]> = [
    ['lax-methods', 'a method it does not have', 'models.noSuchMethod was answered ({"text":"a method I do not have"}), not refused as method_not_implemented'],
    ['lax-protocol', 'an older protocol', 'manifest under protocol 1 was answered ('],
    ['lax-request', 'a bad request', 'models.call with no system prompt was answered ({"text":"hello from the fake"'],
  ];
  for (const [which, judgment, failure] of broken) {
    const ran = kit(folder(t, { which }));
    assert.equal(ran.code, 1, ran.out);
    assert.ok(ran.out.includes(`\n${judgment.padEnd(27)} fails\n  FAIL  ${failure}`), ran.out);
    assert.ok(ran.out.includes('\n1 failure. Report written to '), ran.out);
  }
});

test('a models module that refuses a bad request but asks the host it declares first fails, and is no pass', (t) => {
  const at = folder(t, { which: 'refuses-then-asks' });
  const ran = kit(at);
  assert.equal(ran.code, 1, ran.out);
  assert.ok(
    ran.out.includes(
      '\na bad request               fails\n' +
        '  FAIL  models=@acme/models-echo asked for https://api.echo.example/v1/messages instead of the address it was given in base_url_override: send every request to base_url_override when it is set\n',
    ),
    ran.out,
  );
  assert.equal((JSON.parse(readFileSync(join(at, 'kit-report.json'), 'utf8')) as { ok: boolean }).ok, false);
});

test('an ocr module whose manifest lists no method and that answers whatever it is sent fails each judgment: none is the bridge\'s', (t) => {
  const ran = kit(folder(t, { role: 'ocr', which: 'ocr-lax' }));
  assert.equal(ran.code, 1, ran.out);
  for (const failure of [
    '\nmanifest                    fails\n  FAIL  the manifest does not list ocr.read: it lists each method of the ocr role (ocr.read)\n',
    '\na method it does not have   fails\n  FAIL  ocr.noSuchMethod was answered (',
    '\nan older protocol           fails\n  FAIL  manifest under protocol 1 was answered (',
    '\na bad request               fails\n  FAIL  ocr.read with no bytes was answered (',
  ]) {
    assert.ok(ran.out.includes(failure), ran.out);
  }
  // Its own cases fail too (it never asks its vendor, and reads a two page scan as one): those are not this test's.
});

// A limiter fixture is not here: the module kit builds no limiter in TypeScript, and the four judgments are one code path for every role.
for (const { role, which, kitBlock, manifestFails, badRequest } of [
  // connect refuses a files manifest that lists none of its methods before the kit judges it, so this one lists them.
  { role: 'files', which: 'files-lax' as const, kitBlock: undefined, manifestFails: false, badRequest: 'files.put with no bytes' },
  { role: 'judge', which: 'judge-lax' as const, kitBlock: {}, manifestFails: true, badRequest: 'judge.arbitrate with candidates that are not a list' },
]) {
  test(`a ${role} module that answers whatever it is sent fails each judgment it breaks`, (t) => {
    const ran = kit(folder(t, { role, which, kit: kitBlock }));
    assert.equal(ran.code, 1, ran.out);
    const failures = [
      `\na method it does not have   fails\n  FAIL  ${role}.noSuchMethod was answered (`,
      '\nan older protocol           fails\n  FAIL  manifest under protocol 1 was answered (',
      `\na bad request               fails\n  FAIL  ${badRequest} was answered (`,
    ];
    if (manifestFails) failures.push('\nmanifest                    fails\n  FAIL  the manifest does not list ');
    for (const failure of failures) assert.ok(ran.out.includes(failure), ran.out);
    // A files module's own cases fail too (it keeps nothing), and a judge's (it answers no index): those are not this test's.
    if (role !== 'files' && role !== 'judge') assert.ok(ran.out.includes(`\n${failures.length} failures. Report written to `), ran.out);
  });
}

test('a manifest that lists none of the role\'s methods fails by name', (t) => {
  const ran = kit(folder(t, { which: 'broken' }));
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes('\nmanifest                    fails\n  FAIL  the manifest does not list models.call: it lists each method of the models role (models.call)\n'), ran.out);
  assert.ok(ran.out.includes('\n1 failure. Report written to '), ran.out);
});

test('a file that offers another role\'s contract than lf.role names is refused by the host, by name', (t) => {
  const ran = kit(folder(t, { role: 'ocr' }));
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes("ocr=@acme/models-echo says it fills the ocr role, but its file offers the models role's contract (lf:module/models@0.1.0). (MODULE_CONTRACT_MISMATCH)"), ran.out);
});

test('a block that gives a credential, or base_url_override, is refused by name before anything starts', (t) => {
  const credential = kit(folder(t, { kit: { fake: ['node', 'fake.cjs'], credential: { answers: ['k'] } } }));
  assert.equal(credential.code, 1, credential.out);
  assert.ok(credential.out.includes('lf.kit.credential has no meaning for a module that fills a role: a role module takes no credential; give its key in lf.kit.settings'), credential.out);
  const override = kit(folder(t, { kit: { fake: ['node', 'fake.cjs'], settings: { base_url_override: 'http://127.0.0.1:1/v1' } } }));
  assert.equal(override.code, 1, override.out);
  assert.ok(override.out.includes('lf.kit.settings gives base_url_override: the kit gives a module that fills a role the address of its fake in base_url_override itself; take it out'), override.out);
});

test('the kit\'s variables set by hand to an ordinary project are ignored there, and the host says so once', (t) => {
  const module = folder(t);
  const own = mkdtempSync(join(tmpdir(), 'lf-kit-role-own-'));
  t.after(() => rmSync(own, { recursive: true, force: true }));
  const [initBin, initArgv] = lfCommand(['init']);
  assert.equal(spawnSync(initBin, initArgv, { cwd: own, encoding: 'utf8' }).status, 0);
  writeFileSync(join(own, 'lf.yaml'), `${readFileSync(join(own, 'lf.yaml'), 'utf8')}\ncore:\n  models: "@acme/models-echo"\n`);
  const plain = (env: Record<string, string>) => {
    const [bin, argv] = lfCommand(['check']);
    const ran = spawnSync(bin, argv, { cwd: own, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', ...env } });
    return { code: ran.status, out: ran.stdout, err: ran.stderr };
  };
  const before = plain({});
  const byHand = plain({ LF_KIT_MODULE: `@acme/models-echo=${module}`, LF_KIT_PROJECT: own });
  const ignored = 'listen-fire: LF_KIT_MODULE and LF_KIT_PROJECT are set, but this is not a project listen-fire modules test made for the run that set them, so they are ignored here\n';
  assert.equal(byHand.err.split(ignored).length - 1, 1, byHand.err);
  assert.deepEqual({ code: byHand.code, out: byHand.out, err: byHand.err.replace(ignored, '') }, before, 'the project loads its module as it did without them');
});

test('a role module\'s run with the file cap or a role\'s deadline set in its environment is no verdict, and names the variable', (t) => {
  for (const variable of ['LF_ROLE_FILE_MAX_BYTES', 'LF_ROLE_FILES_DEADLINE_MS']) {
    const [bin, argv] = lfCommand(['modules', 'test', folder(t)]);
    const ran = spawnSync(bin, argv, { encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', [variable]: '100' } });
    const out = `${ran.stdout}${ran.stderr}`;
    assert.equal(ran.status, 2, out);
    assert.ok(out.includes(`${variable} is set in this environment: the kit judges a module that fills a role at the role contract's own numbers`), out);
    assert.ok(!out.includes('FAIL'), out);
  }
});

test('a module that fills the wake role is refused with its code, as the kit\'s own error', (t) => {
  const ran = kit(folder(t, { role: 'wake' }));
  assert.equal(ran.code, 2, ran.out);
  assert.ok(ran.out.includes('wake=@acme/models-echo fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED) listen-fire modules test cannot test it, so it cannot be listed yet; the kit tests a module that fills one of those roles.'), ran.out);
});

// A limiter keeps its count in a database the person gives (`--setting <the address setting>=…?sslmode=disable`); the kit
// never finds one. The probe (crates/module-component/tests/fixture/role-probe, built before the tests) fills the limiter
// role and grants everything; its manifest marks `target` as its address. The runs with a database are in
// integration/module_kit_limiter_postgres.test.ts.
const PROBE = join(resolve(__dirname, '../../../..'), 'crates/module-component/tests/fixture/role-probe/role-probe.wasm');

function probeFolder(t: { after(fn: () => void): void }, kitBlock: object = {}): string {
  const at = mkdtempSync(join(tmpdir(), 'lf-kit-limiter-'));
  t.after(() => rmSync(at, { recursive: true, force: true }));
  copyFileSync(PROBE, join(at, 'role-probe.wasm'));
  const lf = { name: '@acme/probe', role: 'limiter', component: 'role-probe.wasm', capabilities: ['connect'], reaches: [], kit: kitBlock };
  writeFileSync(join(at, 'package.json'), JSON.stringify({ name: '@acme/probe', version: '1.0.0', lf }, null, 2));
  return at;
}

function kitWith(at: string, args: string[]): { code: number; out: string } {
  const cache = mkdtempSync(join(tmpdir(), 'lf-kit-role-cache-'));
  const [bin, argv] = lfCommand(['modules', 'test', at, ...args]);
  const ran = spawnSync(bin, argv, { cwd: at, encoding: 'utf8', env: { ...process.env, NODE_NO_WARNINGS: '1', LF_CACHE_DIR: cache } });
  rmSync(cache, { recursive: true, force: true });
  return { code: ran.status ?? -1, out: `${ran.stdout}${ran.stderr}` };
}

test('a limiter given no database is judged on section 2.0 alone, names each case it did not judge, and exits 2', (t) => {
  const ran = kit(probeFolder(t));
  assert.equal(ran.code, 2, ran.out);
  for (const line of [
    'database                    none given',
    'manifest                    names the limiter role and lists limiter.open, limiter.acquire, limiter.release, limiter.throttle',
    'a method it does not have   refused as method_not_implemented (limiter.noSuchMethod)',
    'an older protocol           refused as protocol_version (manifest under protocol 1)',
    'not judged                  no database (give one with --setting target=postgres://…?sslmode=disable): a call under no limit is granted',
    '; the 35 refused requests; the bucket sizes; two callers at once; the database goes away; the database never answers\n',
    "\nthe kit's own error, not a verdict on the module: 22 judgments need a database, and none was given. Report written to ",
  ]) {
    assert.ok(ran.out.includes(line), `${line}\n---\n${ran.out}`);
  }
  assert.ok(!ran.out.includes('FAIL'), ran.out);
});

test("a limiter given no database names, in its report, the setting a database is given through", (t) => {
  const at = probeFolder(t);
  const ran = kit(at);
  assert.equal(ran.code, 2, ran.out);
  const coverage = (JSON.parse(readFileSync(join(at, 'kit-report.json'), 'utf8')) as { coverage: Record<string, unknown> }).coverage;
  assert.equal(coverage.databaseSetting, 'target');
  assert.equal(coverage.notJudgedBecause, 'no database (give one with --setting target=postgres://…?sslmode=disable)');
});

test('a database address that asks for TLS, or one given in the block, is refused by name before anything starts, its password never printed', (t) => {
  for (const address of ['postgres://lf:pw-never-printed@127.0.0.1:9/lf_kit', 'postgres://lf:pw-never-printed@127.0.0.1:9/lf_kit?sslmode=require']) {
    const ran = kitWith(probeFolder(t), ['--setting', `target=${address}`]);
    assert.equal(ran.code, 2, ran.out);
    assert.ok(ran.out.includes("the kit's own error, not a verdict on the module: --setting target asks for TLS ("), ran.out);
    assert.ok(!ran.out.includes('pw-never-printed'), ran.out);
  }
  const inBlock = kit(probeFolder(t, { settings: { target: 'postgres://lf:pw-never-printed@127.0.0.1:9/lf_kit?sslmode=disable' } }));
  assert.equal(inBlock.code, 2, inBlock.out);
  assert.ok(inBlock.out.includes('lf.kit.settings gives target, the database address: the kit never has a default database; give one with --setting target=…'), inBlock.out);
  assert.ok(!inBlock.out.includes('pw-never-printed'), inBlock.out);
});

test('an address whose password is in its query has it hidden, written and decoded, in the output and in the report', (t) => {
  const password = 'Qz7%2Fr-Vn4xTm9Lw';
  const at = folder(t, { which: 'refuses-address', kit: { fake: ['node', 'fake.cjs'], onlyReads: [{ method: 'POST', path: '/v1/messages' }], settings: { api_key: `tcp://lf@127.0.0.1:9/lf_kit?sslmode=disable&password=${password}` } } });
  const ran = kit(at);
  assert.equal(ran.code, 1, ran.out);
  assert.ok(ran.out.includes('the echo vendor refused the address with the password <hidden>'), ran.out);
  const report = readFileSync(join(at, 'kit-report.json'), 'utf8');
  for (const form of [password, 'Qz7/r-Vn4xTm9Lw']) {
    assert.ok(!ran.out.includes(form), `${form}\n---\n${ran.out}`);
    assert.ok(!report.includes(form), `${form}\n---\n${report}`);
  }
});
