// A one shot command ends right after its last call. The release of that call's place is handed
// to listen-fire's runtime to send, so the dropping thread never waits; every way out of the process
// then waits for the releases still on their way, at most the limiter client's own limit (30 s for
// a limiter run as a process). Before, the last release was never sent, and with a limit of one at
// a time the next run waited for the place to lapse (LIMITER-ATTACK-RECHECK.md, finding N1).
// The limiter here is the test limiter process (limiter_module/serve.ts), which writes each call
// it is asked to a file. With limiter=@lf/postgres: integration/limiter_release_at_exit_postgres.test.ts.

import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { lf, project } from './example';
import { fillLimiterSlot } from './limiter_module/project';

interface Asked {
  method: string;
  granted?: boolean;
  unanswered?: true;
}

function asked(log: string): Asked[] {
  if (!existsSync(log)) return [];
  return readFileSync(log, 'utf8')
    .trim()
    .split('\n')
    .filter((line) => line !== '')
    .map((line) => JSON.parse(line) as Asked);
}

const grants = (calls: Asked[]): number => calls.filter((call) => call.method === 'limiter.acquire' && call.granted === true).length;
const releases = (calls: Asked[]): number => calls.filter((call) => call.method === 'limiter.release').length;

function limitedProject(options: { answerReleases?: number } = {}): { dir: string; log: string } {
  const dir = project();
  const log = join(mkdtempSync(join(tmpdir(), 'lf-limiter-calls-')), 'calls.jsonl');
  fillLimiterSlot(dir, { log, ...options });
  return { dir, log };
}

test('run --event with a limiter process: every place granted is released before the process exits', () => {
  const { dir, log } = limitedProject();
  const ran = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(ran.code, 0, ran.out);
  const calls = asked(log);
  assert.ok(grants(calls) > 0, `the limiter granted nothing: ${JSON.stringify(calls)}`);
  assert.equal(releases(calls), grants(calls), `grants and releases the limiter saw: ${JSON.stringify(calls)}`);
});

test('run --event with a limiter process that never answers the last release: the process exits within the limiter client limit, and says the release was not made', () => {
  const learned = limitedProject();
  assert.equal(lf(learned.dir, 'run', '--event', 'events/company_created.json').code, 0);
  const placesPerRun = grants(asked(learned.log));
  assert.ok(placesPerRun > 0, 'the limiter granted nothing');

  const { dir, log } = limitedProject({ answerReleases: placesPerRun - 1 });
  const started = Date.now();
  const ran = lf(dir, 'run', '--event', 'events/company_created.json');
  const tookMs = Date.now() - started;
  assert.equal(ran.code, 0, ran.out);
  assert.ok(asked(log).some((call) => call.unanswered === true), `the last release was never sent: ${JSON.stringify(asked(log))}`);
  assert.ok(tookMs < 40_000, `the process exited after ${tookMs} ms`);
  const said = ran.out.split('\n').filter((line) => /acme_limits/.test(line) && /release/.test(line));
  assert.equal(said.length, 1, `one line names the limiter and the release not made:\n${ran.out}`);
});
