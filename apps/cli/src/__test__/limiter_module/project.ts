// A project whose limiter slot is filled by the test limiter module (serve.ts).

import { appendFileSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { RELEASE } from '../release';

const SERVE = resolve(__dirname, 'serve.ts');

/** `silent`: it never answers a limiter method; `answerReleases`: it answers that many releases
 *  and never another; `log`: the file it writes each method it is asked to. */
export interface LimiterModuleOptions {
  silent?: boolean;
  answerReleases?: number;
  log?: string;
}

export function limiterModuleProject(options: LimiterModuleOptions = {}): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-limiter-slot-'));
  writeFileSync(join(dir, 'lf.yaml'), `engine: ${RELEASE}\n`);
  fillLimiterSlot(dir, options);
  return dir;
}

/** The test limiter module added to the project at `dir` as its limiter. */
export function fillLimiterSlot(dir: string, { silent = false, answerReleases, log }: LimiterModuleOptions = {}): void {
  mkdirSync(join(dir, 'externals/acme_limits'), { recursive: true });
  const flags = [...(silent ? ['--silent'] : []), ...(answerReleases === undefined ? [] : ['--answer-releases', String(answerReleases)]), ...(log === undefined ? [] : ['--log', log])];
  const command = [process.execPath, '--conditions=movement-engine-internals', '--require', require.resolve('tsx/cjs'), SERVE, ...flags];
  writeFileSync(
    join(dir, 'externals/acme_limits/lf-external.yaml'),
    ['name: acme_limits', 'kind: core', 'slot: limiter', `command: [${command.map((part) => JSON.stringify(part)).join(', ')}]`, ''].join('\n'),
  );
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  limiter: acme_limits\n');
}
