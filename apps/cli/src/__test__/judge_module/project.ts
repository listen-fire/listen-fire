// A project whose judge slot is filled by the test judge module (serve.ts).

import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { z } from 'zod';

const SERVE = resolve(__dirname, 'serve.ts');

/** A value as the question carries it: listen-fire hands the judge the
 *  engine's own encoding (`["o", entries]`, `["l", items]`); anything else is
 *  plain. */
function plain(value: unknown): unknown {
  if (Array.isArray(value) && value.length === 2 && Array.isArray(value[1])) {
    if (value[0] === 'o') return Object.fromEntries(value[1].map((entry: [string, unknown]) => [entry[0], plain(entry[1])]));
    if (value[0] === 'l') return value[1].map(plain);
  }
  if (Array.isArray(value)) return value.map(plain);
  if (value !== null && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([key, member]) => [key, plain(member)]));
  return value;
}

/** One question the judge was asked: the write's fields and the candidates. */
const JudgeQuestion = z.object({
  asserted: z.record(z.string(), z.unknown()),
  candidates: z.array(z.object({ externalId: z.string(), data: z.record(z.string(), z.unknown()) })),
  recordType: z.string(),
  constraints: z.unknown(),
});
export type JudgeQuestion = z.infer<typeof JudgeQuestion>;

/** Installs the judge in `dir`, answering `pick` (a candidate's index) or null; the questions it was asked. */
export function withJudgeModule(dir: string, pick?: number): () => JudgeQuestion[] {
  const log = join(dir, 'judge.log');
  mkdirSync(join(dir, 'externals/acme_judge'), { recursive: true });
  const command = [process.execPath, '--conditions=movement-engine-internals', '--require', require.resolve('tsx/cjs'), SERVE];
  const env = { JUDGE_LOG: log, ...(pick === undefined ? {} : { JUDGE_PICK: String(pick) }) };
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
          .map((line) => JudgeQuestion.parse(plain(JSON.parse(line))))
      : [];
}
