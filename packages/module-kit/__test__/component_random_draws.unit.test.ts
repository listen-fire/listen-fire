// Random values drawn inside a built WebAssembly component, loaded with the
// kit's own loader (`loadComponent`): two instances of one build draw
// different bytes, ids and Math.random values (QuickJS's own Math.random
// replayed the same numbers in every instance of a build), two draws in one
// call differ, 10,000 ids are all different, and 1 MB is roughly even. The
// component is the fixture `fixtures/dicer`; apps/cli's random_component test
// runs the same component through the built listen-fire.

import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

import { PROTOCOL_VERSION } from 'engine-contracts';

import { loadComponent } from '../component_host';
import { moduleContext, noCredential, refusingFiles, refusingKv } from '../in_process';
import { judgeBytes, judgeIds, judgeOnce } from './fixtures/dicer/judge';

jest.setTimeout(180_000);

const quiet = () => undefined;
const ctx = moduleContext({
  tenant: 't',
  credential: noCredential('no credential here'),
  log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
  files: refusingFiles('no files here'),
  kv: refusingKv('no kv here'),
  validateResults: true,
});

type Loaded = Awaited<ReturnType<typeof loadComponent>>;
let built: string;

async function draw(component: Loaded, mode: string): Promise<string> {
  const envelope = { protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'invokePlugin', params: { name: 'draw', config: { mode }, extractedContext: {} } };
  const answer = JSON.parse(await component.call(ctx, { envelope, method: 'invokePlugin' }));
  if (answer.ok !== true) throw new Error(`the component refused: ${JSON.stringify(answer)}`);
  return answer.result.data.value;
}

beforeAll(async () => {
  // Built in a child process: the build is an ES module, which jest does not load.
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(__dirname, 'fixtures/dicer/build.mjs')]);
  built = JSON.parse(stdout).path;
});

test('two instances of one build, and two draws in one call, all draw different bytes, ids and Math.random values', async () => {
  // The loader keeps one instance per file and allowed hosts, so two lists of hosts are two instances.
  const first = await loadComponent(built, { reaches: ['first.example'] });
  const second = await loadComponent(built, { reaches: ['second.example'] });
  expect(first).not.toBe(second);
  const all = judgeOnce(await draw(first, 'once'), await draw(second, 'once'));
  console.log(`two instances, two draws each: ${JSON.stringify(all)}`);
});

test('10,000 ids in one call are all different and all version 4', async () => {
  expect(judgeIds(await draw(await loadComponent(built), 'ids'))).toEqual({ ids: 10_000, distinct: 10_000 });
});

test('1 MB drawn 65,536 bytes at a time is not constant and roughly even', async () => {
  const spread = judgeBytes(await draw(await loadComponent(built), 'bytes'));
  console.log(`1 MB from the component: ${JSON.stringify(spread)}`);
});
