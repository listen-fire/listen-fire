// The models role's answers over the OpenAI client: `models.call` and
// `models.prices`, priced from the table the shared client bills from
// (modules/anthropic/prices.json). Which OpenAI model answers each name a call
// may write is the install's: its `model_map` line, else its `model`, else
// `gpt-5-mini` (modules/models/models.ts's own default for this vendor).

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

import { ChatFailure, chatDetailed, chatStructured, withoutKey, type ChatOptions, type Effort, type ReasoningEffort, type TokenCounts, type Transport } from './openai';

/** The output ceiling of one request when the host names none (the built in client's extraction ceiling). */
const DEFAULT_MAX_TOKENS = 32_000;
/** The model every name goes to when the install names none. */
const DEFAULT_MODEL = 'gpt-5-mini';
const PROVIDER = 'openai';

/**
 * The role's manifest. A role's manifest has no place yet for a module's
 * settings or limits, so they are declared as an adapter's manifest declares
 * them: the key is a secret setting, and at most `concurrentRequests`
 * requests are in flight for each key, kept by the host around each call.
 */
export const MANIFEST: WireSlotManifestShape & { settings: WireModuleSettingShape[]; limits: WireDeclaredLimitShape[] } = {
  protocolVersion: 2,
  name: '@lf/openai',
  kind: 'core',
  slot: 'models',
  methods: [...MODELS_METHODS, MODELS_PRICES_METHOD],
  settings: [
    { name: 'api_key', label: 'OpenAI API key', secret: true },
    { name: 'model', label: 'The OpenAI model every name goes to (default gpt-5-mini)', optional: true },
    { name: 'model_map', label: 'A JSON object from a model name to openai/<model>, for the names that go elsewhere than the model above', optional: true },
  ],
  limits: [{ scope: 'credential', concurrent: behaviour.concurrentRequests }],
};

// ── Model names and prices ──────────────────────────────────────────────────

/** The tier names a call may write, and the registry model each stands for (`claudeModelId`). */
const TIERS: Readonly<Record<string, string>> = { opus: 'claude-opus-4-7', opus5: 'claude-opus-5', haiku: 'claude-haiku-4-5-20251001', sonnet: 'claude-sonnet-5' };

/** The registry name a call's `model` stands for: a tier, or a chat model by its own name. */
function registryName(name: string): string | undefined {
  if (Object.hasOwn(TIERS, name)) return TIERS[name];
  return chatModelNames.find((model) => model === name);
}

const WRITABLE_NAMES = [...Object.keys(TIERS), ...chatModelNames];

const PRICES: Readonly<Record<string, ModelPriceShape>> = pricing.prices;

/** The price of `key` (`provider/wire-model`) in the table. */
export function priceFor(key: string): ModelPriceShape | undefined {
  return Object.hasOwn(PRICES, key) ? PRICES[key] : undefined;
}

/** What a call cost in microdollars; the sum is taken in the built in client's
 *  order, so the rounding agrees to the microdollar. */
export function costMicrodollars(key: string, tokens: TokenCounts): number | undefined {
  const price = priceFor(key);
  if (price === undefined) return undefined;
  const input = tokens.inputTokens * price.input;
  const output = tokens.outputTokens * price.output;
  const cacheRead = tokens.cacheReadTokens * (price.cacheRead ?? price.input);
  const cacheCreation = tokens.cacheCreationTokens * (price.cacheCreation ?? price.input);
  return Math.round(input + output + cacheRead + cacheCreation);
}

// ── The install's settings ──────────────────────────────────────────────────

function text(settings: Record<string, unknown>, name: string): string | undefined {
  const value = settings[name];
  return typeof value === 'string' && value.trim() !== '' ? value.trim() : undefined;
}

/** `provider/wire-model`: a lowercase provider, one slash, a wire model with no whitespace (the platform's own rule for a map line). */
const MAP_VALUE = /^([a-z]+)\/(\S+)$/;

/** The install's `model_map` lines: a registry chat name to the OpenAI model that answers it. */
function ownLines(raw: string | undefined): Map<string, string> {
  const lines = new Map<string, string>();
  if (raw === undefined) return lines;
  let json: unknown;
  try {
    json = JSON.parse(raw);
  } catch (error) {
    throw new SlotRefusal('bad_setting', `models' \`model_map\` is not valid JSON (${error instanceof Error ? error.message : String(error)}): it is an object like {"claude-sonnet-5": "openai/gpt-5"}`);
  }
  if (typeof json !== 'object' || json === null || Array.isArray(json)) {
    throw new SlotRefusal('bad_setting', 'models\' `model_map` must be a JSON object whose values are strings, like {"claude-sonnet-5": "openai/gpt-5"}');
  }
  for (const [name, value] of Object.entries(json)) {
    if (!chatModelNames.some((chat) => chat === name)) {
      throw new SlotRefusal('bad_setting', `models' \`model_map\` names "${name}", which is not a chat model (${chatModelNames.join(', ')})`);
    }
    const match = typeof value === 'string' ? MAP_VALUE.exec(value) : null;
    if (match === null) {
      throw new SlotRefusal('bad_setting', `models' \`model_map\`["${name}"] is ${JSON.stringify(value)}: write it as openai/<model>, lowercase, with no spaces`);
    }
    if (match[1] !== PROVIDER) {
      throw new SlotRefusal('bad_setting', `models' \`model_map\` sends ${name} to ${value}, but this module's vendor is ${PROVIDER}`);
    }
    lines.set(name, match[2]);
  }
  return lines;
}

/** Every chat name to its OpenAI model: the install's own line, else its `model`, else the default. */
interface Install {
  wireModels: ReadonlyMap<string, string>;
}

function readInstall(settings: Record<string, unknown>): Install {
  const own = ownLines(text(settings, 'model_map'));
  const fallback = text(settings, 'model') ?? DEFAULT_MODEL;
  const wireModels = new Map<string, string>();
  for (const name of chatModelNames) {
    const wire = own.get(name) ?? fallback;
    if (priceFor(`${PROVIDER}/${wire}`) === undefined) {
      throw new SlotRefusal('bad_setting', `models sends ${name} to ${PROVIDER}/${wire}, which has no price: name a priced model (modules/anthropic/prices.json lists them)`);
    }
    wireModels.set(name, wire);
  }
  return { wireModels };
}

function wireModelOf(install: Install, name: string): string | undefined {
  const registry = registryName(name);
  return registry === undefined ? undefined : install.wireModels.get(registry);
}

/** `models.prices`: every name a call may write, at its OpenAI model's price. */
export function prices(settings: Record<string, unknown>): ModelsPricesAnswerShape {
  const install = readInstall(settings);
  const table: Record<string, ModelPriceShape> = {};
  for (const name of WRITABLE_NAMES) {
    const wire = wireModelOf(install, name);
    const price = wire === undefined ? undefined : priceFor(`${PROVIDER}/${wire}`);
    if (price !== undefined) table[name] = price;
  }
  return { prices: table };
}

// ── One call ────────────────────────────────────────────────────────────────

/** The names the platform sends an effort for (`usesAdaptiveThinking`); a call to any other sends none. */
function readsEffort(registry: string): boolean {
  return ['claude-opus', 'claude-sonnet-5', 'claude-fable', 'claude-mythos'].some((prefix) => registry.startsWith(prefix));
}

/** OpenAI's ladder stops at `high` (`effortForLevel`). */
function reasoningEffortOf(effort: Effort): ReasoningEffort {
  switch (effort) {
    case 'low':
    case 'medium':
    case 'high':
      return effort;
    case 'xhigh':
      return 'high';
    default: {
      const unhandled: never = effort;
      return unhandled;
    }
  }
}

/** The user turn: the blocks joined when the host sends them, else the user message. OpenAI caches a prompt prefix by itself, so a block's cache mark has nothing to do. */
function userTextOf(request: ModelsCallRequestShape): string {
  return request.blocks !== undefined ? request.blocks.map((block) => block.text).join('') : (request.userMessage ?? '');
}

/** Where a call reaches the vendor, less the key the call's settings give. */
export type Reaching = Omit<Transport, 'apiKey'>;

/** What a call is made with: the install's settings, where it reaches the vendor, and the wire models this loaded copy has learnt take no reasoning effort, each at the base address that refused it (`effortKey`). */
export interface CallContext {
  settings: Record<string, unknown>;
  reaching: Reaching;
  takesNoEffort: Set<string>;
}

export async function callModel(request: ModelsCallRequestShape, context: CallContext): Promise<ModelsCallAnswerShape> {
  const { settings, reaching, takesNoEffort } = context;
  const apiKey = apiKeyOf(settings);
  const install = readInstall(settings);
  const asked = request.model ?? 'sonnet';
  const registry = registryName(asked);
  const model = wireModelOf(install, asked);
  if (registry === undefined || model === undefined) {
    throw new SlotRefusal('bad_request', `models.call: model "${asked}" is not a model name (${WRITABLE_NAMES.join(', ')})`);
  }
  const base = { system: request.system, user: userTextOf(request), model, maxTokens: request.maxTokens ?? DEFAULT_MAX_TOKENS };
  const transport: Transport = { ...reaching, apiKey };
  let answer: { text: string; data?: unknown; usage: TokenCounts; truncated?: true; continuations?: number; effortSteppedDown?: { from: string; to: string } };
  try {
    if (request.schema !== undefined) {
      const reply = await chatStructured({ ...base, structured: { name: request.toolName ?? 'answer', description: request.toolDescription ?? 'The answer, in the shape asked for.', schema: request.schema } }, transport);
      answer = { text: JSON.stringify(reply.data), data: reply.data, usage: reply.usage };
    } else {
      const asked = request.effort !== undefined && readsEffort(registry) ? request.effort : undefined;
      const remembered = effortKey({ baseUrl: reaching.baseUrl, model });
      const sends = asked !== undefined && !takesNoEffort.has(remembered);
      const options: ChatOptions = {
        ...base,
        maxContinuations: request.maxContinuations ?? behaviour.maxChatContinuations,
        ...(sends ? { reasoningEffort: reasoningEffortOf(asked) } : {}),
      };
      const reply = await chatDetailed(options, transport);
      if (reply.effortDropped === true) takesNoEffort.add(remembered);
      answer = {
        text: reply.text,
        usage: reply.usage,
        ...(reply.truncated ? { truncated: true as const, continuations: reply.continuations } : reply.continuations > 0 ? { continuations: reply.continuations } : {}),
        // The contract's field for an effort the call ran below the one asked: `none` is the rung under the lowest.
        ...(asked !== undefined && (!sends || reply.effortDropped === true) ? { effortSteppedDown: { from: asked, to: 'none' } } : {}),
      };
    }
  } catch (error) {
    if (error instanceof ChatFailure) throw new SlotRefusal('model_failed', error.message);
    throw error;
  }
  const microdollars = costMicrodollars(`${PROVIDER}/${model}`, answer.usage);
  // The line the built in client charges a run (`charge_to_run` in
  // crates/lf/src/llm_calls.rs), so a run's cost lines read as they did.
  const label = withoutKey(`model:${model}`, apiKey);
  return {
    text: answer.text,
    ...(answer.data !== undefined ? { data: answer.data } : {}),
    cost: microdollars === undefined ? [] : [{ label, microdollars }],
    usage: answer.usage,
    ...(answer.truncated !== undefined ? { truncated: answer.truncated } : {}),
    ...(answer.continuations !== undefined ? { continuations: answer.continuations } : {}),
    ...(answer.effortSteppedDown !== undefined ? { effortSteppedDown: answer.effortSteppedDown } : {}),
  };
}

/** One loaded copy serves every install, and a proxy or a compatible vendor at one install's base
 *  address may refuse an effort the vendor at another takes: what was refused is kept per address. */
function effortKey(at: { baseUrl: string; model: string }): string {
  return JSON.stringify([at.baseUrl, at.model]);
}

function apiKeyOf(settings: Record<string, unknown>): string {
  const key = settings.api_key;
  if (key === undefined || key === null || key === '') throw new SlotRefusal('missing_setting', 'a model call needs the api_key setting: the OpenAI API key');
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
  // What the vendor has refused a reasoning effort for lasts as long as this loaded copy does.
  const takesNoEffort = new Set<string>();
  return async (method, params, settings) => {
    switch (method) {
      case 'models.call': {
        const request = ModelsCallRequest.safeParse(params);
        if (!request.success) throw new SlotRefusal('bad_request', `models.call: ${request.error.issues.map((issue) => `${issue.path.join('.') || 'request'}: ${issue.message}`).join('; ')}`);
        return callModel(request.data, { settings, reaching: reaching(), takesNoEffort });
      }
      case MODELS_PRICES_METHOD:
        return prices(settings);
      default:
        throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    }
  };
}
