// The module test kit on a module that fills a role (kit_models_echo/, a models module): through `listen-fire modules test`, with
// the real binary, the kit makes its project with the module named under `core:` and connected to its fake through
// `base_url_override`, starts the tool's own bridge for the role, and judges what every module that fills a role must do: its
// manifest, a method it does not have, an older protocol and a bad request, each asked of the module's own handle, since the bridge
// answers some of them itself. A module broken in one of those ways fails that judgment. Until the role's own cases are judged too, the run is
// no pass: it exits 2 and its last line names each case the role requires that was not judged.
// In the kit's project the module is lent only its override's origin: a request to any other host is withheld, written down, and
// fails the call it was made in, even when the module caught the refusal and answered.

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lfCommand } from './example';

const FIXTURE = resolve(__dirname, 'kit_models_echo');

type Which = 'good' | 'broken' | 'asking' | 'lax-methods' | 'lax-protocol' | 'lax-request' | 'refuses-then-asks' | 'ocr-lax' | 'files-lax' | 'judge-lax';

const built: Partial<Record<Which, string>> = {};
function wasm(which: Which): string {
  built[which] ??= execFileSync(process.execPath, [join(FIXTURE, 'build.mjs'), which], { encoding: 'utf8' }).trim();
  return built[which];
}

/** A fake vendor that answers every request with `{}`: no call this run makes reaches it. */
const FAKE = `const http = require('node:http');
const server = http.createServer((req, res) => { res.writeHead(200, { 'content-type': 'application/json' }); res.end('{}'); });
server.listen(0, '127.0.0.1', () => console.log('listening http://127.0.0.1:' + server.address().port + '/v1'));
`;

interface Folder {
  role?: string;
  kit?: Record<string, unknown>;
  which?: Which;
}

/** The module's folder in a temporary place: its file, a fake, and a package.json whose `lf` fills `role`. */
function folder(t: { after(fn: () => void): void }, { role = 'models', kit, which = 'good' }: Folder = {}): string {
  const at = mkdtempSync(join(tmpdir(), 'lf-kit-role-'));
  t.after(() => rmSync(at, { recursive: true, force: true }));
  copyFileSync(wasm(which), join(at, 'models-echo.wasm'));
  writeFileSync(join(at, 'fake.cjs'), FAKE);
  const block = kit ?? { fake: ['node', 'fake.cjs'], onlyReads: [{ method: 'POST', path: '/v1/messages' }] };
  const lf = { name: '@acme/models-echo', role, component: 'models-echo.wasm', reaches: ['api.echo.example'], kit: block };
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

/** The cases a models module must pass to be listed, none of which this listen-fire judges yet. */
const MODELS_NOT_JUDGED = 'one call, one answer; a call that spent tokens costs something; the output ceiling; blocks and a continuation ceiling; no continuations when none are allowed; a schema asks for data; slow down; server error on reads; lost answer on reads; fails every time on reads; not signed in';

test('a module that fills the models role is judged on what every role module must do, and is no pass while its role\'s own cases are not judged', (t) => {
  const at = folder(t);
  const ran = kit(at);
  assert.equal(ran.code, 2, ran.out);
  assert.ok(ran.out.startsWith('models=@acme/models-echo tested by listen-fire '), ran.out);
  assert.match(ran.out, /\nbase_url_override           the kit's proxy, http:\/\/127\.0\.0\.1:\d+\/v1\n/);
  assert.ok(ran.out.includes('\nmanifest                    names the models role and lists models.call\n'), ran.out);
  assert.ok(ran.out.includes('\na method it does not have   refused as method_not_implemented (models.noSuchMethod)\n'), ran.out);
  assert.ok(ran.out.includes('\nan older protocol           refused as protocol_version (manifest under protocol 1)\n'), ran.out);
  assert.ok(ran.out.includes('\na bad request               refused as bad_request (models.call with no system prompt)\n'), ran.out);
  assert.ok(ran.out.includes("\nhosts lent                  only the kit's proxy (api.echo.example withheld)\n"), ran.out);
  assert.ok(ran.out.includes(`\nnot judged                  ${MODELS_NOT_JUDGED}\n`), ran.out);
  assert.ok(ran.out.includes(`\nno failures in 4 judgments, but this is not a pass: 11 cases the models role requires were not judged (${MODELS_NOT_JUDGED}). Report written to `), ran.out);
  assert.ok(!ran.out.includes('\nno failures. '), ran.out);
  const report = JSON.parse(readFileSync(join(at, 'kit-report.json'), 'utf8')) as { ok: boolean; module: string; coverage: { role: string; judgments: Array<{ name: string; ok: boolean }>; notJudged: string[] } };
  assert.equal(report.ok, false);
  assert.equal(report.coverage.notJudged.join('; '), MODELS_NOT_JUDGED);
  assert.equal(report.module, 'models=@acme/models-echo');
  assert.equal(report.coverage.role, 'models');
  assert.deepEqual(report.coverage.judgments.map((j) => [j.name, j.ok]), [['manifest', true], ['a method it does not have', true], ['an older protocol', true], ['a bad request', true]]);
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
    ['lax-request', 'a bad request', 'models.call with no system prompt was answered ({"text":"echo: x"'],
  ];
  for (const [which, judgment, failure] of broken) {
    const ran = kit(folder(t, { which }));
    assert.equal(ran.code, 1, ran.out);
    assert.ok(ran.out.includes(`\n${judgment.padEnd(28)}fails\n  FAIL  ${failure}`), ran.out);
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
  assert.ok(ran.out.includes('\n4 failures. Report written to '), ran.out);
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
    assert.ok(ran.out.includes(`\n${failures.length} failures. Report written to `), ran.out);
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

test('a module that fills the wake role is refused with its code, as the kit\'s own error', (t) => {
  const ran = kit(folder(t, { role: 'wake' }));
  assert.equal(ran.code, 2, ran.out);
  assert.ok(ran.out.includes('wake=@acme/models-echo fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED) listen-fire modules test cannot test it, so it cannot be listed yet; the kit tests a module that fills one of those roles.'), ran.out);
});
