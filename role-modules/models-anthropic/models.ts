// The models role's answers over the Anthropic client: `models.call` and
// `models.prices`, priced from @lf/anthropic's table (modules/anthropic/
// prices.json), the very file listen-fire's built in client bills from.

import { chatModelNames } from 'engine-contracts/model_names';
import type { WireDeclaredLimitShape, WireModuleSettingShape } from 'engine-contracts/protocol';
import {
  MODELS_METHODS,
  MODELS_PRICES_METHOD,
  ModelsCallRequest,
  type ModelPriceShape,
  type ModelsCallAnswerShape,
  type ModelsCallRequestShape,
  type ModelsPricesAnswerShape,
  type WireSlotManifestShape,
} from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import behaviour from '../../modules/anthropic/behaviour.json';
import pricing from '../../modules/anthropic/prices.json';

import { ChatFailure, chatDetailed, withoutKey, type ChatOptions, type TokenCounts, type Transport } from './anthropic';

/** The output ceiling of one request when the host names none (the built in client's extraction ceiling). */
const DEFAULT_MAX_TOKENS = 32_000;

/**
 * The role's manifest. A role's manifest has no place yet for a module's
 * settings or limits, so they are declared as an adapter's manifest declares
 * them: the key is a secret setting, and at most `concurrentRequests`
 * requests are in flight for each key, kept by the host around each call.
 */
export const MANIFEST: WireSlotManifestShape & { settings: WireModuleSettingShape[]; limits: WireDeclaredLimitShape[] } = {
  protocolVersion: 2,
  name: '@lf/anthropic',
  kind: 'core',
  slot: 'models',
  methods: [...MODELS_METHODS, MODELS_PRICES_METHOD],
  settings: [{ name: 'api_key', label: 'Anthropic API key', secret: true }],
  limits: [{ scope: 'credential', concurrent: behaviour.concurrentRequests }],
};

// ── Model names and prices ──────────────────────────────────────────────────

/** The tier names a call may write, and the model each names on Anthropic's wire (`wire_model`). */
const TIERS: Readonly<Record<string, string>> = { opus: 'claude-opus-4-7', opus5: 'claude-opus-5', haiku: 'claude-haiku-4-5-20251001', sonnet: 'claude-sonnet-5' };

/** What a call's `model` names on the wire: a tier, or a chat model by its own name. */
export function wireModel(name: string): string | undefined {
  if (Object.hasOwn(TIERS, name)) return TIERS[name];
  return chatModelNames.find((model) => model === name);
}

const PRICES: Readonly<Record<string, ModelPriceShape>> = pricing.prices;

/** The price of `key` (`provider/wire-model`) in the table. */
export function priceFor(key: string): ModelPriceShape | undefined {
  return Object.hasOwn(PRICES, key) ? PRICES[key] : undefined;
}

/** What a call cost in microdollars (`costMicrodollars`); the sum is taken in
 *  the built in client's order, so the rounding agrees to the microdollar. */
export function costMicrodollars(key: string, tokens: TokenCounts): number | undefined {
  const price = priceFor(key);
  if (price === undefined) return undefined;
  const input = tokens.inputTokens * price.input;
  const output = tokens.outputTokens * price.output;
  const cacheRead = tokens.cacheReadTokens * (price.cacheRead ?? price.input);
  const cacheCreation = tokens.cacheCreationTokens * (price.cacheCreation ?? price.input);
  return Math.round(input + output + cacheRead + cacheCreation);
}

/** `models.prices`: every name a call may write, at its wire model's price (`builtin_prices`). */
export function prices(): ModelsPricesAnswerShape {
  const table: Record<string, ModelPriceShape> = {};
  for (const name of [...Object.keys(TIERS), ...chatModelNames]) {
    const wire = wireModel(name);
    const price = wire === undefined ? undefined : priceFor(`anthropic/${wire}`);
    if (price !== undefined) table[name] = price;
  }
  return { prices: table };
}

// ── One call ────────────────────────────────────────────────────────────────

/** A schema is asked for in words and the reply read as JSON, as the built in models door does. */
function systemFor(request: ModelsCallRequestShape): string {
  if (request.schema === undefined) return request.system;
  return `${request.system}\n\nAnswer with one JSON value matching this JSON schema, and nothing else:\n${JSON.stringify(request.schema)}`;
}

/** The reply read as JSON: whole, else the inside of a fenced block, else its text. */
function dataOf(reply: string): unknown {
  const fenced = /```(?:json)?\s*([\s\S]*?)```/.exec(reply);
  for (const candidate of [reply, fenced?.[1]]) {
    if (candidate === undefined) continue;
    try {
      return JSON.parse(candidate);
    } catch {
      // the next reading
    }
  }
  return reply;
}

/** Where a call reaches the vendor, less the key the call's settings give. */
export type Reaching = Omit<Transport, 'apiKey'>;

/** What a call is made with: the key its settings give, and where it reaches the vendor. */
export interface CallContext {
  apiKey: string;
  reaching: Reaching;
}

export async function callModel(request: ModelsCallRequestShape, context: CallContext): Promise<ModelsCallAnswerShape> {
  const { apiKey, reaching } = context;
  const asked = request.model ?? 'sonnet';
  const model = wireModel(asked);
  if (model === undefined) throw new SlotRefusal('bad_request', `models.call: model "${asked}" is not a model name (${[...Object.keys(TIERS), ...chatModelNames].join(', ')})`);
  // The host sends both with the same text; the blocks carry the cache marks.
  const user: ChatOptions['user'] = request.blocks ?? request.userMessage ?? '';
  const options: ChatOptions = {
    system: systemFor(request),
    user,
    model,
    maxTokens: request.maxTokens ?? DEFAULT_MAX_TOKENS,
    maxContinuations: request.maxContinuations ?? behaviour.maxChatContinuations,
    ...(request.effort !== undefined ? { effort: request.effort } : {}),
  };
  let reply;
  try {
    reply = await chatDetailed(options, { ...reaching, apiKey });
  } catch (error) {
    if (error instanceof ChatFailure) throw new SlotRefusal('model_failed', error.message);
    throw error;
  }
  const microdollars = costMicrodollars(`anthropic/${model}`, reply.usage);
  // The line the built in client charges a run (`charge_to_run` in
  // crates/lf/src/llm_calls.rs), so a run's cost lines read as they did.
  const label = withoutKey(`model:${model}`, apiKey);
  return {
    text: reply.text,
    ...(request.schema !== undefined ? { data: dataOf(reply.text) } : {}),
    cost: microdollars === undefined ? [] : [{ label, microdollars }],
    usage: reply.usage,
    ...(reply.truncated ? { truncated: true, continuations: reply.continuations } : reply.continuations > 0 ? { continuations: reply.continuations } : {}),
    ...(reply.steppedDown !== undefined ? { effortSteppedDown: reply.steppedDown } : {}),
  };
}

function apiKeyOf(settings: Record<string, unknown>): string {
  const key = settings.api_key;
  if (key === undefined || key === null || key === '') throw new SlotRefusal('missing_setting', 'a model call needs the api_key setting: the Anthropic API key');
  if (typeof key !== 'string') throw new SlotRefusal('bad_setting', 'the api_key setting is not a text');
  return key;
}

/** The role's answers, reaching the vendor through `reaching`. A refusal's or a
 *  failure's text is the last thing to leave, so the key's runs are taken out of
 *  it here too: a text built from a setting's value would repeat it. */
export function modelsAnswer(reaching: () => Reaching): SlotAnswer {
  const answer = answerOf(reaching);
  return async (method, params, settings) => {
    try {
      return await answer(method, params, settings);
    } catch (error) {
      const key = settings.api_key;
      if (typeof key !== 'string' || !(error instanceof Error)) throw error;
      if (error instanceof SlotRefusal) throw new SlotRefusal(error.code, withoutKey(error.message, key), error.data);
      throw new Error(withoutKey(error.message, key));
    }
  };
}

function answerOf(reaching: () => Reaching): SlotAnswer {
  return async (method, params, settings) => {
    switch (method) {
      case 'models.call': {
        const request = ModelsCallRequest.safeParse(params);
        if (!request.success) throw new SlotRefusal('bad_request', `models.call: ${request.error.issues.map((issue) => `${issue.path.join('.') || 'request'}: ${issue.message}`).join('; ')}`);
        return callModel(request.data, { apiKey: apiKeyOf(settings), reaching: reaching() });
      }
      case MODELS_PRICES_METHOD:
        return prices();
      default:
        throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    }
  };
}
