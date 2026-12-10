// The models a customer's extraction (`extractOne(content, Node)`) reaches. By default a fake that answers
// without the network and charges a fixed price per call, so the cost cap
// can be seen to hold; with ANTHROPIC_API_KEY set, Claude through the
// models slot's module for Claude (@lf/anthropic), charged at its real price.

import { anthropicClient, anthropicKeyedChatProvider, makeAnthropicExtractCallClient } from '@listen-fire/anthropic';
import { models, type ChatModelName } from '@listen-fire/engine/public/models';
import type { ExtractCallModelClient } from '@listen-fire/engine/public/embed';

/** What the fake charges for one call, in microdollars. */
export const FAKE_CALL_MICRODOLLARS = 2_000;

/** Answers every extraction with one record whose `Line` field is the last
 *  line of what it was asked, at a fixed price. A program reads the answer off
 *  a node with a described text field called `Line`. */
export function fakeModels(): ExtractCallModelClient {
  return {
    call: async (input) => {
      const asked = input.blocks.map((block) => block.text).join('\n').trim();
      const lastLine = asked.split('\n').at(-1) ?? '';
      const quote = input.blocks[0]?.text ?? '';
      return {
        parsedJson: { record: { Line: { value: `(fake model) ${lastLine.slice(0, 200)}`, evidence: { item: 0, quote } } } },
        cost: [{ source: 'fake-model', microdollars: FAKE_CALL_MICRODOLLARS }],
      };
    },
  };
}

/** Claude, on the SaaS's own Anthropic key. */
export function anthropicModels(apiKey: string): ExtractCallModelClient {
  const client = anthropicClient({
    chatCallFor: (name: ChatModelName) => {
      if (models[name].home !== 'anthropic') throw new Error(`model "${name}" is not served by Anthropic`);
      return {
        client: anthropicKeyedChatProvider({ apiKey }),
        wireModel: name,
        resolved: { preferred: name, provider: 'anthropic', wireModel: name },
      };
    },
    recordUsage: async () => {},
    logFields: () => ({}),
  });
  return makeAnthropicExtractCallClient({ chat: client.anthropicChatDetailed });
}

/** The models this process uses: Claude when it has a key, else the fake. */
export function modelsFromEnv(env: Readonly<Record<string, string | undefined>>): ExtractCallModelClient {
  const key = env.ANTHROPIC_API_KEY;
  return key !== undefined && key !== '' ? anthropicModels(key) : fakeModels();
}
