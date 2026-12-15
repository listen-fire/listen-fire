// judge=@lf/model's answer to the judge role: the identity judge's rules and
// prompts (judge.ts, prompts/), with its one model call asked of the host's
// models role, so it runs on whatever fills that role and holds no key of its
// own. What each asked call cost is the answer's `cost`, charged to the run
// that asked. The judge is given no Jev client: the generative judge decides.

import { z } from 'zod';

import { JUDGE_METHODS, JudgeArbitrateRequest, type JudgeArbitrateAnswerShape, type WireSlotManifestShape } from 'engine-contracts/slots';
import { WireExternalRecordRef, type WireCostLineShape } from 'engine-contracts';
import type { ModuleModels, ModuleSpend } from '@listen-fire/module-kit/define';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { createIdentityJudge } from './judge';

export const MANIFEST: WireSlotManifestShape = { protocolVersion: 2, name: '@lf/model', kind: 'core', slot: 'judge', methods: [...JUDGE_METHODS] };

/** A candidate as a search answers it; the judge reads only its `data`, so
 *  one that names no system is still a candidate. */
const Candidate = WireExternalRecordRef.extend({ adapterType: z.string().default('') });

/** The judge's answer, its model calls asked of `models`. */
export function judgeAnswer(models: (spend: ModuleSpend) => ModuleModels): SlotAnswer {
  return async (method, params) => {
    if (method !== 'judge.arbitrate') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    const request = JudgeArbitrateRequest.safeParse(params);
    const candidates = Candidate.array().safeParse(params.candidates);
    if (!request.success || !candidates.success) {
      const issues = [...(request.error?.issues ?? []), ...(candidates.error?.issues ?? [])];
      throw new SlotRefusal('bad_request', `judge.arbitrate: ${issues.map((issue) => `${issue.path.join('.') || 'request'}: ${issue.message}`).join('; ')}`);
    }
    const cost: WireCostLineShape[] = [];
    let judgeUnavailable: string | undefined;
    const judge = createIdentityJudge({
      askModel: async ({ label, model, system, user, validator }) =>
        models({ charge: (line) => void cost.push(line) }).chatStructured({
          label,
          model,
          system,
          userMessage: user,
          schema: validator,
          toolName: 'verdict',
          toolDescription: 'Which candidate, if any, is the same entity, and how sure.',
        }),
    });
    const index = await judge.arbitrateEntityCandidates({
      ...request.data,
      candidates: candidates.data,
      onJudgeUnavailable: (message) => {
        judgeUnavailable = message;
      },
    });
    const answer: JudgeArbitrateAnswerShape = { index, cost, ...(judgeUnavailable !== undefined ? { judgeUnavailable } : {}) };
    return answer;
  };
}
