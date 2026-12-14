// `listen-fire serve` with a limiter that never answers (LIMITER-ATTACK.md
// finding 5). Opening the session waits out at most one limiter call (the
// limiter role's 30 s). A project whose opening calls a module through the
// limiter then stops, naming the limiter; one whose opening makes no limiter
// call serves, and a door that needs no limiter answers.

import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { lfCommand, project } from './example';
import { fillLimiterSlot, limiterModuleProject } from './limiter_module/project';

type Started = { outcome: { serving: string } | { exited: string }; elapsedMs: number; stop(): void };

/** `serve` in `dir`, until it prints its serving line or exits (at most 40 s). */
async function serveUntilReady(dir: string): Promise<Started> {
  const started = Date.now();
  const server = spawn(...lfCommand(['serve', '--port', '0']), { cwd: dir, env: { ...process.env, NODE_NO_WARNINGS: '1' }, stdio: ['ignore', 'pipe', 'pipe'] });
  const lines: string[] = [];
  const outcome = await new Promise<Started['outcome']>((resolveOutcome, reject) => {
    const timer = setTimeout(() => reject(new Error(`neither served nor exited in 40 s; saw:\n${lines.join('\n')}`)), 40_000);
    server.once('exit', () => {
      clearTimeout(timer);
      resolveOutcome({ exited: lines.join('\n') });
    });
    for (const output of [server.stdout, server.stderr]) {
      createInterface({ input: output }).on('line', (line) => {
        lines.push(line);
        if (/serving on http:\/\/127\.0\.0\.1:\d+/.test(line)) {
          clearTimeout(timer);
          resolveOutcome({ serving: line });
        }
      });
    }
  });
  return { outcome, elapsedMs: Date.now() - started, stop: () => server.kill('SIGKILL') };
}

test('serve with a limiter that never answers, whose opening makes no limiter call, serves at once and a door that needs no limiter answers', async () => {
  const started = await serveUntilReady(limiterModuleProject({ silent: true }));
  try {
    assert.ok('serving' in started.outcome, `serve did not serve: ${JSON.stringify(started.outcome)}`);
    assert.ok(started.elapsedMs < 10_000, `the serving line came after ${started.elapsedMs} ms`);
    const port = Number(/:(\d+)\//.exec(started.outcome.serving)?.[1]);
    const asked = Date.now();
    const answer = await fetch(`http://127.0.0.1:${port}/files/no-such-file`, { signal: AbortSignal.timeout(5_000) });
    assert.equal(answer.status, 404);
    assert.ok(Date.now() - asked < 2_000, `a door that needs no limiter answered after ${Date.now() - asked} ms`);
  } finally {
    started.stop();
  }
});

test('serve with a limiter that never answers, whose opening calls a module through it, stops within about 35 s naming the limiter', async () => {
  const dir = project();
  fillLimiterSlot(dir, { silent: true });
  const started = await serveUntilReady(dir);
  try {
    assert.ok('exited' in started.outcome, `serve served: ${JSON.stringify(started.outcome)}`);
    assert.match(started.outcome.exited, /the limiter module acme_limits: limiter\.open: did not answer within 30s/);
    assert.ok(started.elapsedMs < 35_000, `serve stopped after ${started.elapsedMs} ms`);
  } finally {
    started.stop();
  }
});
