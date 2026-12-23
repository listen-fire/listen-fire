// The host's models, as a module reaches them: a module served as a process
// POSTs each call to the host's models door (`hostModels`) and reads one
// `HostModelAnswer`; the host bills nothing itself, so each answer's cost is
// charged to the call that asked and rides that call's response `cost` to the
// run, and each call names its team in `x-listen-fire-team`. A component that fills
// the judge role and declares `models` hands each call to the host through
// `lf:module/host-models` (component/host_models.ts) and reads its answer without
// a cost: the host charges that call itself. An adapter or plugin component hands
// calls over the same import and reads the cost the host's door answers.

import { HostModelAnswer, type HostDoorModelAnswerShape, type HostModelRequestShape } from 'engine-contracts/protocol';
import { z } from 'zod';

import type { ModuleChat, ModuleModels, ModuleSpend } from './define';

export interface HostModelsDoor {
  /** `{host}/api/public/adapter/{adapterType}/models`. */
  url: string;
  /** The headers the push doors take (the install's secret). */
  headers: Readonly<Record<string, string>>;
}

/** Carries one request to the host and answers what the host answered, unread. */
export type AskingHost = (request: HostModelRequestShape) => Promise<unknown>;

/** Carries one request to the host and answers what it answered, read. */
export type AnsweringHost = (request: HostModelRequestShape) => Promise<HostDoorModelAnswerShape>;

/** The models a module reaches through `answered`. */
export function modelsAnswering(answered: AnsweringHost): ModuleModels {
  const base = (input: ModuleChat): HostModelRequestShape => ({
    label: input.label,
    system: input.system,
    userMessage: input.userMessage,
    ...(input.model !== undefined ? { model: input.model } : {}),
    ...(input.effort !== undefined ? { effort: input.effort } : {}),
  });
  return {
    chat: async (input) => (await answered(base(input))).text,
    chatStructured: async (input) => {
      const answer = await answered({
        ...base(input),
        schema: z.toJSONSchema(input.schema),
        toolName: input.toolName,
        toolDescription: input.toolDescription,
      });
      return input.schema.parse(answer.data);
    },
  };
}

/** The models a module reaches through `ask`, each answer's cost charged to `spend`. */
export function modelsAsking(ask: AskingHost): (spend: ModuleSpend) => ModuleModels {
  return (spend) =>
    modelsAnswering(async (request) => {
      const answer = HostModelAnswer.parse(await ask(request));
      for (const line of answer.cost) spend.charge(line);
      return answer;
    });
}

export function hostModels(door: HostModelsDoor): (spend: ModuleSpend, call: { tenant: string }) => ModuleModels {
  return (spend, call) =>
    modelsAsking(async (request) => {
      const response = await fetch(door.url, {
        method: 'POST',
        headers: { 'content-type': 'application/json', ...door.headers, ...(call.tenant !== '' ? { 'x-listen-fire-team': call.tenant } : {}) },
        body: JSON.stringify(request),
      });
      if (!response.ok) throw new Error(`the host's models door answered ${response.status}: ${await response.text()}`);
      return response.json();
    })(spend);
}
