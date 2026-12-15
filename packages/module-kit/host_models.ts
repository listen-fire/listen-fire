// The host's models, as a module reaches them: a module served as a process
// POSTs each call to the host's models door (`hostModels`); a component that
// fills the judge role and declares `models` hands it to the host through
// `lf:module/host-models` (component/host_models.ts). Both send one
// `HostModelRequest` and read one `HostModelAnswer`, which the host answers
// through its models role. The host bills nothing itself; each answer's cost
// is charged to the call that asked, so it rides that call's response `cost`
// to the run.

import { HostModelAnswer, type HostModelRequestShape } from 'engine-contracts/protocol';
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

/** The models a module reaches through `ask`, each answer's cost charged to `spend`. */
export function modelsAsking(ask: AskingHost): (spend: ModuleSpend) => ModuleModels {
  return (spend) => {
    const answered = async (request: HostModelRequestShape) => {
      const answer = HostModelAnswer.parse(await ask(request));
      for (const line of answer.cost) spend.charge(line);
      return answer;
    };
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
  };
}

export function hostModels(door: HostModelsDoor): (spend: ModuleSpend) => ModuleModels {
  return modelsAsking(async (request) => {
    const response = await fetch(door.url, {
      method: 'POST',
      headers: { 'content-type': 'application/json', ...door.headers },
      body: JSON.stringify(request),
    });
    if (!response.ok) throw new Error(`the host's models door answered ${response.status}: ${await response.text()}`);
    return response.json();
  });
}
