// The identity judge's recorded replay (__fixtures__/replay.json, recorded on
// the platform before the judge moved out of it, and kept there until the
// repositories split): each case holds the inputs, what the model and Jev
// answered, and everything the judge did in return (its decision, the prompts
// it sent, the Jev requests, the failures it reported). Every case is played
// through this module's rules and through @lf/judge-llm's, and both must give
// what was recorded: the same decisions and the same prompts, byte for byte.

import fs from 'node:fs';
import path from 'node:path';

import { z } from 'zod';

import { BudgetExhausted, aiExpressionSettings, claudeModelId } from 'movement-engine/public/models';
import type { ExternalRecordRef } from 'movement-engine/public/adapter';
import type { UniquenessConstraints } from 'engine-contracts/uniqueness';

import { createIdentityJudge as nodeJudge } from '../../../modules/judge-llm/judge';
import { createIdentityJudge, JUDGE_MODEL, type IdentityJudgeDeps, type JevJudgeClient } from '../judge';

const recorded: ReplayCase[] = JSON.parse(fs.readFileSync(path.join(__dirname, '../__fixtures__/replay.json'), 'utf8'));

type Scripted =
  | { returns: unknown }
  | { throws: string }
  | { throwsBudgetExhausted: true }
  | { throwsJevConfiguration: string }
  | { throwsJevRequest: string };

interface ReplayCase {
  name: string;
  env: Record<string, string>;
  operation: 'judge' | 'arbitrate' | 'metered';
  input: { asserted: Record<string, unknown>; candidates: ExternalRecordRef[]; recordType: string; constraints?: UniquenessConstraints };
  model: Scripted[];
  jev: Scripted[];
  expected: Observed;
}

interface Observed {
  outcome: { result: unknown } | { threw: string };
  modelCalls: { name: string; model: unknown; system: string; user: string }[];
  jevCalls: { state: unknown; questions: unknown; label: unknown }[];
  unavailable: string[];
}

/** The platform's two Jev failures, by the names the recording printed. */
class JevConfigurationError extends Error {
  name = 'JevConfigurationError';
}
class JevRequestError extends Error {
  name = 'JevRequestError';
}

function play(script: Scripted[]): () => Promise<unknown> {
  let next = 0;
  return async () => {
    const step = script[next++];
    if (step === undefined) throw new Error('replay script exhausted');
    if ('returns' in step) return step.returns;
    if ('throws' in step) throw new Error(step.throws);
    if ('throwsBudgetExhausted' in step) throw new BudgetExhausted([]);
    if ('throwsJevConfiguration' in step) throw new JevConfigurationError(step.throwsJevConfiguration);
    throw new JevRequestError(step.throwsJevRequest);
  };
}

/** The platform's Jev client as the recording saw it: on by its flag, loud without its key. */
function jevOf(env: Record<string, string>, script: Scripted[], calls: Observed['jevCalls']): JevJudgeClient {
  const scripted = play(script);
  return {
    enabled: () => env.JEV_ENTITY_RESOLUTION === 'true',
    assertConfigured: () => {
      if (env.JEV_KEY === undefined || env.JEV_KEY === '') {
        throw new JevConfigurationError('JEV_ENTITY_RESOLUTION is true, so entity matching judges through Jev — but JEV_KEY is not set. Set JEV_KEY, or unset JEV_ENTITY_RESOLUTION.');
      }
    },
    ask: async (input, options) => {
      calls.push({ state: input.state, questions: input.questions, label: options.label });
      return (await scripted()) as never;
    },
    isConfigurationError: (err) => err instanceof JevConfigurationError,
  };
}

type Judge = (deps: IdentityJudgeDeps) => Pick<ReturnType<typeof createIdentityJudge>, 'judgeEntityMatch' | 'arbitrateEntityCandidates'>;

async function observe(make: Judge, replayCase: ReplayCase): Promise<Observed> {
  const modelCalls: Observed['modelCalls'] = [];
  const jevCalls: Observed['jevCalls'] = [];
  const unavailable: string[] = [];
  const scriptedModel = play(replayCase.model);
  const judge = make({
    askModel: async ({ label, model, system, user }) => {
      modelCalls.push({ name: label, model, system, user });
      return (await scriptedModel()) as never;
    },
    jev: jevOf(replayCase.env, replayCase.jev, jevCalls),
  });
  const { asserted, candidates, recordType, constraints = { any: [] } } = replayCase.input;
  const onJudgeUnavailable = (message: string) => void unavailable.push(message);
  try {
    const result =
      replayCase.operation === 'judge'
        ? await judge.judgeEntityMatch({ asserted, candidates, recordType, onJudgeUnavailable })
        : await judge.arbitrateEntityCandidates({ asserted, candidates, recordType, constraints, languageVersion: '0.18.0', onJudgeUnavailable });
    return { outcome: { result }, modelCalls, jevCalls, unavailable };
  } catch (err) {
    return { outcome: { threw: err instanceof Error ? `${err.name}: ${err.message}` : String(err) }, modelCalls, jevCalls, unavailable };
  }
}

const MeteredAnswer = z.object({ index: z.number().nullable(), judgeUnavailable: z.string().optional() });

/** A metered case's recorded answer, as the arbitration it wraps decides it: the meter is the host's, which this module has no part in. */
function asArbitration(replayCase: ReplayCase): ReplayCase {
  if (replayCase.operation !== 'metered') return replayCase;
  const { outcome } = replayCase.expected;
  if (!('result' in outcome)) return { ...replayCase, operation: 'arbitrate' };
  const { index, judgeUnavailable } = MeteredAnswer.parse(outcome.result);
  // A metered answer carries a judge that failed as `judgeUnavailable`, where the arbitration tells its callback.
  const unavailable = judgeUnavailable === undefined ? [] : [judgeUnavailable];
  return { ...replayCase, operation: 'arbitrate', expected: { ...replayCase.expected, outcome: { result: index }, unavailable } };
}

it('has the recorded cases', () => {
  expect(recorded.length).toBe(86);
});

it('names the model the engine names for a careful call', () => {
  expect(JUDGE_MODEL).toBe(claudeModelId(aiExpressionSettings('careful').model));
});

describe.each([
  ['judge=@lf/model', createIdentityJudge],
  ['@lf/judge-llm', nodeJudge],
] as const)('%s on the recorded replay', (_name, make) => {
  it.each(recorded.map((each) => [each.name, asArbitration(each)] as const))('%s', async (_case, replayCase) => {
    expect(await observe(make, replayCase)).toEqual(replayCase.expected);
  });
});
