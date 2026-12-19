// One answer from a module is refused above lf.yaml's `maxAnswerBytes` (default
// 16 MiB). The fake module (answer_shape_module) answers 17 MiB of records to a
// walk of its `Notes` when a `big` file sits beside it.

import './no_module_process';
import { after, test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { appendFileSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { lf, project } from './example';
import { lf as interactive } from './interactive';
import { ok, within } from './step_helpers';

const PROGRAM = `questions = connect #questions

function go(run: <manual-[:Invocations]->>) {
  ids = questions-[n:Notes]-> {
    return n.Id
  }
  fail("read the notes")
}

listen to manual-[:Invocations]-> fire go
`;

function notes(settings?: string): string {
  const dir = project();
  rmSync(join(dir, 'movements/companies.mvt'));
  const folder = join(dir, 'externals/questions');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, 'answer_shape_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'big'), '');
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: questions\nkind: adapter\ncommand: [node, serve.mjs]\n');
  writeFileSync(join(dir, 'movements/go.mvt'), PROGRAM);
  if (settings !== undefined) appendFileSync(join(dir, 'lf.yaml'), `\n${settings}\n`);
  return dir;
}

test('an answer past 16 MiB fails the run by name', () => {
  const dir = notes();
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 1, run.out);
  assert.ok(
    run.out.includes(
      '"questions" answered getRelated with more than 16777216 bytes, the most one answer may be (lf.yaml\'s maxAnswerBytes). Read fewer records at a time (a LIMIT, a narrower WHERE), or raise maxAnswerBytes.',
    ),
    run.out,
  );
});

test('maxAnswerBytes raised lets it through', () => {
  const dir = notes('maxAnswerBytes: 33554432');
  const run = lf(dir, 'run', 'go');
  assert.equal(run.code, 1, run.out);
  assert.ok(run.out.includes('read the notes'), run.out);
  assert.ok(!run.out.includes('maxAnswerBytes'), run.out);
});

test('maxAnswerBytes of 0, or text, refuses the project by name', () => {
  for (const value of ['0', '-1', '1.5', '"16MiB"', 'lots']) {
    const dir = notes(`maxAnswerBytes: ${value}`);
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 1, `${value}: ${checked.out}`);
    assert.ok(
      checked.out.includes('lf.yaml: maxAnswerBytes: a whole number, at least 1, of the bytes one answer from a module may be (default 16777216)'),
      `${value}: ${checked.out}`,
    );
  }
});

// A WebAssembly component hands the host its whole answer, which the host measures against the same limit.
// The component is host_limits_module's plain one, run against a vendor on loopback; the limit is set low so no
// 16 MiB answer is built.
const roots: string[] = [];
const servers: Server[] = [];
after(() => {
  for (const server of servers) server.close();
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

test('a component\'s answer past maxAnswerBytes fails the run by name', { timeout: 5 * 60_000 }, async () => {
  const module = resolve(__dirname, 'host_limits_module');
  const wasm = (JSON.parse(execFileSync(process.execPath, [join(module, 'build.mjs')], { encoding: 'utf8' }).trim().split('\n').pop() ?? '') as { plain: string }).plain;
  const vendor = createServer((_request, response) => {
    response.writeHead(200, { 'Content-Type': 'application/json' });
    response.end('{}');
  });
  servers.push(vendor);
  await new Promise<void>((listening) => vendor.listen(0, '127.0.0.1', listening));
  const address = vendor.address();
  assert.ok(address !== null && typeof address === 'object');
  const base = `http://127.0.0.1:${address.port}`;

  const root = mkdtempSync(join(tmpdir(), 'lf-answer-limit-'));
  roots.push(root);
  const modules = join(root, 'modules');
  mkdirSync(join(modules, 'host-limits'), { recursive: true });
  copyFileSync(wasm, join(modules, 'host-limits', 'hostlimits.wasm'));
  writeFileSync(join(modules, 'host-limits', 'package.json'), JSON.stringify({ name: '@lf/host-limits', version: '0.0.0', lf: { name: '@lf/host-limits', component: 'hostlimits.wasm', reaches: [new URL(base).host] } }));
  assert.equal(lf(root, 'init', 'proj').code, 0);
  const dir = join(root, 'proj');
  const env = { LF_MODULES_DIR: modules };
  await ok('connect', interactive(dir, ['connect', '@lf/host-limits', '--yes', '--base-url', base], { env }));
  await ok('credential add', interactive(dir, ['credential', 'add', '--module', '@lf/host-limits', 'cred_a'], { answers: ['token-a'], env }));
  writeFileSync(
    join(dir, 'movements/walk.mvt'),
    `x = connect \`@lf/host-limits\` using cred_a

function walk(run: <manual-[:Invocations]->>) {
  return only(x-[:Items]->)?.Statuses
}

listen to manual-[:Invocations]-> fire walk
`,
  );
  appendFileSync(join(dir, 'lf.yaml'), '\nmaxAnswerBytes: 20\n');
  const running = interactive(dir, ['run', 'walk'], { env });
  const { code, out } = await within('run walk', running.done, 120_000).catch((error: unknown) => {
    running.stop();
    throw error;
  });
  assert.equal(code, 1, out);
  assert.match(out, /"@lf\/host-limits" answered \w+ with more than 20 bytes, the most one answer may be \(lf\.yaml's maxAnswerBytes\)\./, out);
});
