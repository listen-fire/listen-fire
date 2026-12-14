// A project whose limiter slot is filled by the test limiter module (serve.ts).

import { appendFileSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { RELEASE } from '../release';

const SERVE = resolve(__dirname, 'serve.ts');

export function limiterModuleProject(options: { silent?: boolean } = {}): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-limiter-slot-'));
  writeFileSync(join(dir, 'lf.yaml'), `engine: ${RELEASE}\n`);
  fillLimiterSlot(dir, options);
  return dir;
}

/** The test limiter module added to the project at `dir` as its limiter;
 *  `silent`, it never answers a limiter method. */
export function fillLimiterSlot(dir: string, { silent = false }: { silent?: boolean } = {}): void {
  mkdirSync(join(dir, 'externals/acme_limits'), { recursive: true });
  const command = [process.execPath, '--conditions=movement-engine-internals', '--require', require.resolve('tsx/cjs'), SERVE, ...(silent ? ['--silent'] : [])];
  writeFileSync(
    join(dir, 'externals/acme_limits/lf-external.yaml'),
    ['name: acme_limits', 'kind: core', 'slot: limiter', `command: [${command.map((part) => JSON.stringify(part)).join(', ')}]`, ''].join('\n'),
  );
  appendFileSync(join(dir, 'lf.yaml'), 'core:\n  limiter: acme_limits\n');
}
