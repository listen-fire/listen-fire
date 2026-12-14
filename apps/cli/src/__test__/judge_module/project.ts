// A project whose judge slot is filled by the test judge module (serve.ts).

import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { z } from 'zod';

const SERVE = resolve(__dirname, 'serve.ts');

/** One question the judge was asked: the write's fields and the candidates. */
const JudgeQuestion = z.object({
  asserted: z.record(z.string(), z.unknown()),
  candidates: z.array(z.object({ externalId: z.string(), data: z.record(z.string(), z.unknown()) })),
  recordType: z.string(),
  constraints: z.unknown(),
});
export type JudgeQuestion = z.infer<typeof JudgeQuestion>;

/** Installs the judge in `dir`, answering `pick` (a candidate's index), null,
 *  or with `'fails'` an error for every question; the questions it was asked,
 *  as a judge module receives them. */
export function withJudgeModule(dir: string, pick?: number | 'fails'): () => JudgeQuestion[] {
  const log = join(dir, 'judge.log');
  mkdirSync(join(dir, 'externals/acme_judge'), { recursive: true });
  const command = [process.execPath, '--conditions=movement-engine-internals', '--require', require.resolve('tsx/cjs'), SERVE];
  const env = { JUDGE_LOG: log, ...(pick === undefined ? {} : pick === 'fails' ? { JUDGE_FAILS: '1' } : { JUDGE_PICK: String(pick) }) };
  writeFileSync(
    join(dir, 'externals/acme_judge/lf-external.yaml'),
    [
      'name: acme_judge',
      'kind: core',
      'slot: judge',
      `command: [${command.map((part) => JSON.stringify(part)).join(', ')}]`,
      'env:',
      ...Object.entries(env).map(([name, value]) => `  ${name}: ${JSON.stringify(value)}`),
      '',
    ].join('\n'),
  );
  appendFileSync(join(dir, 'lf.yaml'), '\ncore:\n  judge: acme_judge\n');
  return () =>
    existsSync(log)
      ? readFileSync(log, 'utf8')
          .split('\n')
          .filter((line) => line !== '')
          .map((line) => JudgeQuestion.parse(JSON.parse(line)))
      : [];
}
