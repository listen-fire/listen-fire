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

/** What the test judge answers every question with: a candidate's index
 *  (`pick`), null when absent; `{ index }` for any value as the index, a
 *  wrong one included; `'fails'` or `{ fails }` for an error, the test's own
 *  message or the one given. */
export type JudgeAnswer = number | 'fails' | { index: unknown } | { fails: string };

/** Installs the judge in `dir`, answering as `answer` says; the questions it
 *  was asked, as a judge module receives them. */
export function withJudgeModule(dir: string, answer?: JudgeAnswer): () => JudgeQuestion[] {
  const log = join(dir, 'judge.log');
  mkdirSync(join(dir, 'externals/acme_judge'), { recursive: true });
  const command = [process.execPath, '--conditions=movement-engine-internals', '--require', require.resolve('tsx/cjs'), SERVE];
  const env = { JUDGE_LOG: log, ...answerEnv(answer) };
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

function answerEnv(answer: JudgeAnswer | undefined): Record<string, string> {
  if (answer === undefined) return {};
  if (answer === 'fails') return { JUDGE_FAILS: 'the test judge fails every question' };
  if (typeof answer === 'number') return { JUDGE_INDEX: JSON.stringify(answer) };
  if ('fails' in answer) return { JUDGE_FAILS: answer.fails };
  return { JUDGE_INDEX: JSON.stringify(answer.index) };
}
