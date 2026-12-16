// The example project (examples/lf-acme), copied into a temporary folder per
// test, and the real `listen-fire` binary (lf_bin.ts) run against it.

import { spawn, spawnSync } from 'node:child_process';
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { lfBinary } from './lf_bin';

/** The command and arguments that run `listen-fire <args>`. */
export function lfCommand(args: readonly string[]): [string, string[]] {
  return [lfBinary(), [...args]];
}
export const EXAMPLE = resolve(__dirname, '../../../../examples/lf-acme');

/** The example project; with a fixture, its movements replaced by the
 *  fixture's folder (movements/<name>). */
export function project(fixture?: string): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-example-'));
  cpSync(EXAMPLE, dir, { recursive: true, filter: (src) => !src.includes(`${EXAMPLE}/.lf`) });
  mkdirSync(join(dir, '.lf'), { recursive: true });
  cpSync(join(dir, 'secrets.example.yaml'), join(dir, '.lf', 'secrets.yaml'));
  chmodSync(join(dir, '.lf', 'secrets.yaml'), 0o600);
  if (fixture !== undefined) {
    rmSync(join(dir, 'movements'), { recursive: true });
    cpSync(resolve(__dirname, 'movements', fixture), join(dir, 'movements'), { recursive: true });
  }
  return dir;
}

export function lf(dir: string, ...args: string[]): { code: number; out: string } {
  const run = spawnSync(...lfCommand(args), {
    cwd: dir,
    encoding: 'utf8',
    env: { ...process.env, NODE_NO_WARNINGS: '1' },
  });
  // A process that never started has no output to explain the failure itself.
  const failedToStart = run.error === undefined ? '' : `${run.error.message}\n`;
  return { code: run.status ?? -1, out: `${failedToStart}${run.stdout}${run.stderr}` };
}

export interface Served {
  port: number;
  lines: string[];
  /** Resolves with the first output line matching, or rejects after `ms`. */
  waitFor(pattern: RegExp, ms?: number): Promise<string>;
  stop(): Promise<void>;
  /** Sends `signal` and returns; `exited` ends when the process has. */
  signal(signal: 'SIGTERM' | 'SIGINT'): void;
  exited: Promise<void>;
  /** Killed outright, as a crash leaves it: nothing it does on stopping runs. */
  kill(): Promise<void>;
}

/** `listen-fire serve` on a free port (or the `--port` in `args`), its output and
 *  its error output collected (the errors shown as they come too). */
export async function served(dir: string, args: string[] = [], env: Record<string, string> = {}): Promise<Served> {
  const portArgs = args.includes('--port') ? [] : ['--port', '0'];
  const server = spawn(...lfCommand(['serve', ...portArgs, ...args]), {
    cwd: dir,
    env: { ...process.env, NODE_NO_WARNINGS: '1', ...env },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  const lines: string[] = [];
  const waiters: Array<{ pattern: RegExp; resolve: (line: string) => void }> = [];
  server.stderr!.on('data', (chunk) => process.stderr.write(chunk));
  for (const output of [server.stdout!, server.stderr!]) createInterface({ input: output }).on('line', (line) => {
    lines.push(line);
    for (const w of [...waiters]) {
      if (w.pattern.test(line)) {
        waiters.splice(waiters.indexOf(w), 1);
        w.resolve(line);
      }
    }
  });
  const waitFor = (pattern: RegExp, ms = 20_000) =>
    new Promise<string>((resolveLine, reject) => {
      const seen = lines.find((l) => pattern.test(l));
      if (seen !== undefined) return resolveLine(seen);
      const timer = setTimeout(() => reject(new Error(`no line matching ${pattern} in ${ms}ms; saw:\n${lines.join('\n')}`)), ms);
      waiters.push({ pattern, resolve: (line) => (clearTimeout(timer), resolveLine(line)) });
    });
  const exited = new Promise<void>((resolveExit) => server.once('exit', () => resolveExit()));
  const line = await Promise.race([
    waitFor(/serving on http:\/\/127\.0\.0\.1:(\d+)/),
    exited.then(() => {
      throw new Error(`listen-fire serve exited:\n${lines.join('\n')}`);
    }),
  ]).catch((error: unknown) => {
    // A serve that never became ready is stopped, so the test run can end.
    server.kill('SIGKILL');
    throw error;
  });
  const port = Number(/:(\d+)\//.exec(line)?.[1]);
  return {
    port,
    lines,
    waitFor,
    signal: (signal) => {
      server.kill(signal);
    },
    exited,
    stop: async () => {
      server.kill('SIGTERM');
      await exited;
    },
    kill: async () => {
      server.kill('SIGKILL');
      await exited;
    },
  };
}

/** The port the started external listens on, read from its own state. */
export function externalPort(dir: string): number {
  return Number(readFileSync(join(dir, '.lf/externals/acme_crm/port'), 'utf8'));
}

export function crmCompanies(dir: string): Array<{ externalId: string; fields: { Name: string } }> {
  const file = join(dir, '.lf/externals/acme_crm/state.json');
  if (!existsSync(file)) return [];
  return (JSON.parse(readFileSync(file, 'utf8')) as { companies: Array<{ externalId: string; fields: { Name: string } }> }).companies;
}

export function companies(dir: string): string[] {
  return crmCompanies(dir).map((c) => c.fields.Name);
}
