// A one shot command ends right after its last call. The release of that call's place is handed
// to listen-fire's runtime to send, so the dropping thread never waits; every way out of the process
// then waits for the releases still on their way, at most the limiter client's own limit (30 s for
// a limiter run as a process). Before, the last release was never sent, and with a limit of one at
// a time the next run waited for the place to lapse (LIMITER-ATTACK-RECHECK.md, finding N1).
// The limiter here is the test limiter process (limiter_module/serve.ts), which writes each call
// it is asked to a file. With limiter=@lf/postgres: integration/limiter_release_at_exit_postgres.test.ts.

import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createHmac } from 'node:crypto';
import { test } from 'node:test';
import { lf, project, served } from './example';
import { fillLimiterSlot } from './limiter_module/project';

interface Asked {
  method: string;
  granted?: boolean;
  unanswered?: boolean;
}

function askedOf(line: string): Asked {
  const parsed: unknown = JSON.parse(line);
  if (typeof parsed !== 'object' || parsed === null || !('method' in parsed) || typeof parsed.method !== 'string') throw new Error(`not a call the limiter logged: ${line}`);
  return {
    method: parsed.method,
    ...('granted' in parsed && typeof parsed.granted === 'boolean' ? { granted: parsed.granted } : {}),
    ...('unanswered' in parsed && typeof parsed.unanswered === 'boolean' ? { unanswered: parsed.unanswered } : {}),
  };
}

function asked(log: string): Asked[] {
  if (!existsSync(log)) return [];
  return readFileSync(log, 'utf8')
    .trim()
    .split('\n')
    .filter((line) => line !== '')
    .map(askedOf);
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

test('run --event with a limiter process that never answers the last release: the process exits within the limiter client limit, and says the release was not made', { timeout: 120_000 }, () => {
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

/** Resolves once `held` is true of the calls the limiter logged, or rejects after `ms`. */
async function untilLogged(log: string, held: (calls: Asked[]) => boolean, ms = 20_000): Promise<void> {
  const deadline = Date.now() + ms;
  while (!held(asked(log))) {
    if (Date.now() > deadline) throw new Error(`the limiter never logged what was waited for: ${JSON.stringify(asked(log))}`);
    await new Promise((done) => setTimeout(done, 100));
  }
}

test('serve stopped by SIGTERM while a call holds its one place at the limits door: the place is released before it exits', { timeout: 120_000 }, async () => {
  const { dir, log } = limitedProject();
  // acme_crm is counted at the door, one call at a time, and its write holds its place for a minute.
  const external = join(dir, 'externals/acme_crm/lf-external.yaml');
  writeFileSync(external, readFileSync(external, 'utf8').replace('env:\n', 'env:\n  ACME_CRM_HOLD_MS: "60000"\n'));
  const serving = await served(dir, ['--ephemeral']);
  try {
    const body = readFileSync(join(dir, 'events/webhook_body.json'));
    const signature = createHmac('sha256', 'dev-acme-webhook-secret').update(body).digest('hex');
    // Not awaited: the delivery is answered once its run's write is made, a minute from now.
    const delivered = fetch(`http://127.0.0.1:${serving.port}/hooks/acme_crm/acme`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-listen-fire-signature': signature },
      body,
    }).catch(() => undefined);
    // The calls before the write are counted and released by listen-fire; the write keeps its place.
    await untilLogged(log, (calls) => grants(calls) > releases(calls));
    await serving.stop();
    await delivered;
  } finally {
    await serving.stop();
  }
  const calls = asked(log);
  assert.equal(releases(calls), grants(calls), `the place held when the signal landed was released before the exit: ${JSON.stringify(calls)}`);
});
