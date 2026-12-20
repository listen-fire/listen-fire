// The real `listen-fire` run as a person runs it: its questions answered on stdin as
// they come, its output watched line by line.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { lfCommand } from './example';

export interface Running {
  /** Resolves with the first output line matching. */
  line(pattern: RegExp): Promise<string>;
  /** Answer the next question(s). After `answers` only with `more: true`: that input is otherwise ended. */
  answer(...lines: string[]): void;
  done: Promise<{ code: number; out: string }>;
  /** Stops it with SIGTERM, so it cleans up as it would in CI; nothing when it has already exited. */
  stop(): void;
}

/** `answers`, when given, are every line the command is to read: the input ends after them, so a question beyond them fails by name at once (`the input ended before … was answered`) and never waits. `more: true` keeps it open for lines sent later with `answer(...)`, as a sign in that waits for a pasted redirect needs. Without `answers` the input stays open, for `answer(...)` or for a command that asks nothing. */
export function lf(dir: string, args: string[], options: { answers?: string[]; more?: boolean; env?: Record<string, string> } = {}): Running {
  const child = spawn(...lfCommand(args), { cwd: dir, env: { ...process.env, NODE_NO_WARNINGS: '1', ...options.env } });
  let out = '';
  const waiters: { pattern: RegExp; resolve: (line: string) => void }[] = [];
  const scan = () => {
    for (const waiter of [...waiters]) {
      const found = out.split('\n').find((l) => waiter.pattern.test(l));
      if (found !== undefined) {
        waiters.splice(waiters.indexOf(waiter), 1);
        waiter.resolve(found);
      }
    }
  };
  child.stdout.on('data', (c) => ((out += c), scan()));
  child.stderr.on('data', (c) => ((out += c), scan()));
  const done = new Promise<{ code: number; out: string }>((resolve) => child.on('close', (code) => resolve({ code: code ?? -1, out })));
  let inputEnded = false;
  const answer = (...lines: string[]) => {
    assert.ok(!inputEnded, `answer(${JSON.stringify(lines)}) came after the input was ended by the \`answers\` option (\`more: true\` keeps it open)`);
    child.stdin.write(lines.map((l) => `${l}\n`).join(''));
  };
  if (options.answers !== undefined) {
    answer(...options.answers);
    if (options.more !== true) {
      child.stdin.end();
      inputEnded = true;
    }
  }
  return {
    line: (pattern) =>
      new Promise((resolve, reject) => {
        waiters.push({ pattern, resolve });
        scan();
        void done.then(({ out: all }) => reject(new Error(`listen-fire exited before printing ${pattern}:\n${all}`)));
      }),
    answer,
    done,
    stop: () => {
      if (child.exitCode === null && child.signalCode === null) child.kill('SIGTERM');
    },
  };
}

export async function ok(running: Running): Promise<string> {
  const { code, out } = await running.done;
  assert.equal(code, 0, out);
  return out;
}


/** A port that was free a moment ago: what a sign-in's `--headless --redirect-port` takes, so test files running side by side never contend for one. */
export async function freePort(): Promise<number> {
  const server = createServer();
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  await new Promise<void>((done) => server.close(() => done()));
  return address.port;
}
