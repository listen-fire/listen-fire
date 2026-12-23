// The ocr role's answers over the Gemini API: `ocr.read` and `ocr.prices`
// (docs/contracts/ocr-slot.md). The file goes inline to the install's model
// with an instruction to transcribe it, and the answer is priced from the
// table the shared client bills from (packages/anthropic/prices.json), by the
// token counts the reply carries. Which Gemini model reads is the install's:
// its `model_map` line for `claude-sonnet-5` (the model a call named `sonnet`
// goes to), else its `model`, else `gemini-3.8-flash`.

import { chatModelNames } from 'engine-contracts/model_names';
import type { WireDeclaredLimitShape, WireModuleSettingShape } from 'engine-contracts/protocol';
import {
  OCR_METHODS,
  OCR_PRICES_METHOD,
  OCR_UNSUPPORTED_TYPE_CODE,
  OcrReadRequest,
  type ModelPriceShape,
  type OcrPricesAnswerShape,
  type OcrReadAnswerShape,
  type WireSlotManifestShape,
} from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer, type SlotContext } from 'module-runtime/module_wire/slot_answer';

import behaviour from './behaviour.json';
import pricing from './prices.json';

import { ReadFailure, generate, withoutKey, type TokenCounts, type Transport } from './gemini_read';

const PROVIDER = 'gemini';
/** The model every read goes to when the install names none. */
const DEFAULT_MODEL = 'gemini-3.8-flash';
/** The chat name whose model line the install's `model_map` gives the reader. */
const READER_NAME = 'claude-sonnet-5';

/** Gemini bills a PDF page, and an image up to a tile, as this many input tokens (`tokens_per_page`). */
const DEFAULT_TOKENS_PER_PAGE = 258;
/** Room for a long document's text; a transcription cut short is refused, not returned (`max_output_tokens`). */
const DEFAULT_MAX_OUTPUT_TOKENS = 32_000;
/** The most bytes of a file sent inline: the API takes 20 MB of request in all, and base64 adds a third (`max_file_bytes`). */
const DEFAULT_MAX_FILE_BYTES = 15_000_000;
/** How long one request to the API may take before it is abandoned (`request_timeout_ms`). */
const DEFAULT_REQUEST_TIMEOUT_MS = 600_000;

/** Where each page's text begins: the line the Document AI OCR module writes too (its own repository, @listen-fire/document-ai), so a program reads either module's text the same way. */
const PAGE_START = '>>PAGE_START<<';

const SYSTEM = [
  'You transcribe documents.',
  "Answer with the file's text exactly as it is written, page by page in reading order, and nothing else: no commentary, no summary, no markdown fences.",
  `Begin each page with a line holding only ${PAGE_START}.`,
  'Write a table row by row, its cells separated by " | ". Leave out text you cannot read rather than guessing it.',
].join(' ');

/** The image types the Gemini API reads, and a PDF. */
const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/heic', 'image/heif'];

/**
 * The role's manifest. A role's manifest has no place yet for a module's
 * settings or limits, so they are declared as an adapter's manifest declares
 * them: the key is a secret setting, and at most `concurrentRequests`
 * requests are in flight for each key, kept by the host around each call.
 */
export const MANIFEST: WireSlotManifestShape & { settings: WireModuleSettingShape[]; limits: WireDeclaredLimitShape[] } = {
  protocolVersion: 2,
  name: '@lf/gemini',
  kind: 'core',
  slot: 'ocr',
  methods: [...OCR_METHODS, OCR_PRICES_METHOD],
  settings: [
    { name: 'api_key', label: 'Gemini API key', secret: true },
    { name: 'model', label: `The Gemini model that reads a file (default ${DEFAULT_MODEL})`, optional: true },
    { name: 'model_map', label: 'A JSON object from a model name to gemini/<model>; the line for claude-sonnet-5 picks the model that reads a file, over the model above', optional: true },
    { name: 'max_output_tokens', label: `The most tokens of text one read may write (default ${DEFAULT_MAX_OUTPUT_TOKENS})`, optional: true },
    { name: 'max_file_bytes', label: `The most bytes of one file sent to the API (default ${DEFAULT_MAX_FILE_BYTES})`, optional: true },
    { name: 'request_timeout_ms', label: `How many milliseconds one request to the API may take (default ${DEFAULT_REQUEST_TIMEOUT_MS})`, optional: true },
    { name: 'tokens_per_page', label: `The input tokens a page is priced at by ocr.prices (default ${DEFAULT_TOKENS_PER_PAGE})`, optional: true },
  ],
  limits: [{ scope: 'credential', concurrent: behaviour.concurrentRequests }],
};

// ── The install's settings ──────────────────────────────────────────────────

function text(settings: Record<string, unknown>, name: string): string | undefined {
  const value = settings[name];
  return typeof value === 'string' && value.trim() !== '' ? value.trim() : undefined;
}

/** A number setting: its default when the install leaves it out, else a positive whole number or a refusal by name. */
function whole(settings: Record<string, unknown>, name: string, fallback: number): number {
  const value = settings[name];
  if (value === undefined || value === null || (typeof value === 'string' && value.trim() === '')) return fallback;
  const number = typeof value === 'string' ? Number(value.trim()) : value;
  if (typeof number !== 'number' || !Number.isSafeInteger(number) || number < 1) {
    throw new SlotRefusal('bad_setting', `the ${name} setting is ${JSON.stringify(value)}, which is not a positive whole number: write it like ${fallback}, or leave it out for the default`);
  }
  return number;
}

/** `provider/wire-model`: a lowercase provider, one slash, a wire model with no whitespace (the platform's own rule for a map line). */
const MAP_VALUE = /^([a-z]+)\/(\S+)$/;

/** The install's `model_map` lines: a registry chat name to the Gemini model that answers it. */
function mapLines(raw: string | undefined): Map<string, string> {
  const lines = new Map<string, string>();
  if (raw === undefined) return lines;
  let json: unknown;
  try {
    json = JSON.parse(raw);
  } catch (error) {
    throw new SlotRefusal('bad_setting', `the model_map setting is not valid JSON (${error instanceof Error ? error.message : String(error)}): it is an object like {"claude-sonnet-5": "gemini/gemini-3.1-pro-preview"}`);
  }
  if (typeof json !== 'object' || json === null || Array.isArray(json)) {
    throw new SlotRefusal('bad_setting', 'the model_map setting must be a JSON object whose values are strings, like {"claude-sonnet-5": "gemini/gemini-3.1-pro-preview"}');
  }
  for (const [name, value] of Object.entries(json)) {
    if (!chatModelNames.some((chat) => chat === name)) {
      throw new SlotRefusal('bad_setting', `the model_map setting names "${name}", which is not a chat model (${chatModelNames.join(', ')})`);
    }
    const match = typeof value === 'string' ? MAP_VALUE.exec(value) : null;
    if (match === null) {
      throw new SlotRefusal('bad_setting', `the model_map setting's "${name}" is ${JSON.stringify(value)}: write it as gemini/<model>, lowercase, with no spaces`);
    }
    if (match[1] !== PROVIDER) {
      throw new SlotRefusal('bad_setting', `the model_map setting sends ${name} to ${value}, but this module's vendor is ${PROVIDER}`);
    }
    lines.set(name, match[2]);
  }
  return lines;
}

const PRICES: Readonly<Record<string, ModelPriceShape>> = pricing.prices;

function priceFor(model: string): ModelPriceShape | undefined {
  const key = `${PROVIDER}/${model}`;
  return Object.hasOwn(PRICES, key) ? PRICES[key] : undefined;
}

interface Install {
  model: string;
  price: ModelPriceShape;
  maxOutputTokens: number;
  maxFileBytes: number;
  requestTimeoutMs: number;
  tokensPerPage: number;
}

function readInstall(settings: Record<string, unknown>): Install {
  const model = mapLines(text(settings, 'model_map')).get(READER_NAME) ?? text(settings, 'model') ?? DEFAULT_MODEL;
  const price = priceFor(model);
  if (price === undefined) {
    throw new SlotRefusal('bad_setting', `a file is read on ${PROVIDER}/${model}, which has no price: name a priced model (prices.json, in this module's folder, lists them)`);
  }
  return {
    model,
    price,
    maxOutputTokens: whole(settings, 'max_output_tokens', DEFAULT_MAX_OUTPUT_TOKENS),
    maxFileBytes: whole(settings, 'max_file_bytes', DEFAULT_MAX_FILE_BYTES),
    requestTimeoutMs: whole(settings, 'request_timeout_ms', DEFAULT_REQUEST_TIMEOUT_MS),
    tokensPerPage: whole(settings, 'tokens_per_page', DEFAULT_TOKENS_PER_PAGE),
  };
}

function apiKeyOf(settings: Record<string, unknown>): string {
  const key = settings.api_key;
  if (key === undefined || key === null || key === '') throw new SlotRefusal('missing_setting', 'a file read needs the api_key setting, a Gemini API key');
  if (typeof key !== 'string') throw new SlotRefusal('bad_setting', 'the api_key setting is not a text');
  return key;
}

// ── The file ────────────────────────────────────────────────────────────────

const BASE64_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const BASE64_VALUE = (() => {
  const table = new Uint8Array(128);
  for (let at = 0; at < BASE64_ALPHABET.length; at += 1) table[BASE64_ALPHABET.charCodeAt(at)] = at;
  return table;
})();

/** The bytes a standard base64 text spells, or undefined when it is not one. */
function decoded(base64: string): Uint8Array | undefined {
  if (base64.length % 4 !== 0 || !/^[A-Za-z0-9+/]*={0,2}$/.test(base64)) return undefined;
  const padding = base64.endsWith('==') ? 2 : base64.endsWith('=') ? 1 : 0;
  const out = new Uint8Array((base64.length / 4) * 3 - padding);
  let at = 0;
  for (let i = 0; i < base64.length; i += 4) {
    const chunk = (BASE64_VALUE[base64.charCodeAt(i)] << 18) | (BASE64_VALUE[base64.charCodeAt(i + 1)] << 12) | (BASE64_VALUE[base64.charCodeAt(i + 2)] << 6) | BASE64_VALUE[base64.charCodeAt(i + 3)];
    if (at < out.length) out[at++] = (chunk >> 16) & 255;
    if (at < out.length) out[at++] = (chunk >> 8) & 255;
    if (at < out.length) out[at++] = chunk & 255;
  }
  return out;
}

function bytesOf(name: string): number[] {
  return [...name].map((character) => character.charCodeAt(0));
}
const TYPE_KEY = bytesOf('/Type');
const PAGE_KEY = bytesOf('/Page');

function isSpace(byte: number): boolean {
  return byte === 32 || byte === 9 || byte === 10 || byte === 13 || byte === 12 || byte === 0;
}

function isLetter(byte: number): boolean {
  return (byte >= 65 && byte <= 90) || (byte >= 97 && byte <= 122) || (byte >= 48 && byte <= 57);
}

function matches(bytes: Uint8Array, at: number, key: number[]): boolean {
  for (let offset = 0; offset < key.length; offset += 1) if (bytes[at + offset] !== key[offset]) return false;
  return true;
}

/** A PDF's pages, counted in its bytes (`/Type /Page`, not `/Pages`); at least one. */
function pdfPages(bytes: Uint8Array): number {
  let pages = 0;
  for (let at = 0; at + TYPE_KEY.length < bytes.length; at += 1) {
    if (bytes[at] !== 47 || !matches(bytes, at, TYPE_KEY)) continue;
    let next = at + TYPE_KEY.length;
    while (next < bytes.length && isSpace(bytes[next])) next += 1;
    if (matches(bytes, next, PAGE_KEY) && !isLetter(bytes[next + PAGE_KEY.length] ?? 32)) pages += 1;
  }
  return Math.max(1, pages);
}

/** The size of what `base64` spells, from its length alone. */
function sizeOf(base64: string): number {
  const padding = base64.endsWith('==') ? 2 : base64.endsWith('=') ? 1 : 0;
  return Math.floor((base64.length / 4) * 3) - padding;
}

// ── The two methods ─────────────────────────────────────────────────────────

/** Where a read reaches the vendor, less the key the call's settings give. */
export type Reaching = Omit<Transport, 'apiKey' | 'requestTimeoutMs'>;

/** `ocr.prices`: the least a page costs, its tokens at the model's input price, in dollars. */
export function prices(settings: Record<string, unknown>): OcrPricesAnswerShape {
  const install = readInstall(settings);
  return { perPage: (install.tokensPerPage * install.price.input) / 1_000_000 };
}

/** Whether the vendor counted any token, and so billed the read. */
function billed(usage: TokenCounts): boolean {
  return usage.inputTokens + usage.outputTokens + usage.cacheReadTokens > 0;
}

/** One `ocr.read`. */
export async function readFile(params: Record<string, unknown>, settings: Record<string, unknown>, reaching: Reaching): Promise<OcrReadAnswerShape> {
  const request = OcrReadRequest.safeParse(params);
  if (!request.success) throw new SlotRefusal('bad_request', `ocr.read: ${request.error.issues.map((issue) => `${issue.path.join('.') || 'request'}: ${issue.message}`).join('; ')}`);
  const { bytes, contentType, name } = request.data;
  const apiKey = apiKeyOf(settings);
  const install = readInstall(settings);
  const mimeType = contentType.split(';')[0].trim().toLowerCase();
  const isPdf = mimeType === 'application/pdf';
  if (!isPdf && !IMAGE_TYPES.includes(mimeType)) {
    throw new SlotRefusal(OCR_UNSUPPORTED_TYPE_CODE, `a file read takes PDFs and images (${IMAGE_TYPES.join(', ')}), not ${contentType}`);
  }
  const size = sizeOf(bytes);
  if (size > install.maxFileBytes) {
    throw new SlotRefusal('file_too_large', `${name ?? 'a file'} is ${size} bytes; a file is sent to the Gemini API at most ${install.maxFileBytes} bytes long (the max_file_bytes setting)`);
  }
  const file = decoded(bytes);
  if (file === undefined) throw new SlotRefusal('bad_request', 'ocr.read: bytes: expected the file bytes, base64');
  const price = install.price;
  const costOf = (usage: TokenCounts) => {
    const microdollars = Math.round(usage.inputTokens * price.input + usage.outputTokens * price.output + usage.cacheReadTokens * (price.cacheRead ?? price.input));
    // The cost line the run is charged: the read's model, as the models role names its lines.
    return [{ label: withoutKey(`${PROVIDER}/${install.model}`, apiKey), microdollars }];
  };
  let reply;
  try {
    reply = await generate(
      {
        model: install.model,
        system: SYSTEM,
        file: { mimeType, data: bytes },
        instruction: 'Transcribe this file.',
        maxTokens: install.maxOutputTokens,
      },
      { ...reaching, apiKey, requestTimeoutMs: install.requestTimeoutMs },
    );
  } catch (error) {
    // A read the vendor billed and that then failed is charged what it cost, so a run's cost limit counts it.
    if (error instanceof ReadFailure) throw new SlotRefusal('module_error', error.message, billed(error.usage) ? { cost: costOf(error.usage) } : undefined);
    throw error;
  }
  return { text: reply.text, pages: isPdf ? pdfPages(file) : 1, cost: costOf(reply.usage) };
}

/** The role's answers, reaching the vendor through `reaching`, made for each call from its `ctx`. A refusal's or a
 *  failure's text is the last thing to leave, so the key's runs are taken out
 *  of it here too: a text built from a setting's value would repeat it. */
export function ocrAnswer(reaching: (ctx: SlotContext) => Reaching): SlotAnswer {
  const answer: SlotAnswer = async (method, params, settings, ctx) => {
    switch (method) {
      case 'ocr.read':
        return readFile(params, settings, reaching(ctx));
      case OCR_PRICES_METHOD:
        return prices(settings);
      default:
        throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    }
  };
  return async (method, params, settings, ctx) => {
    try {
      return await answer(method, params, settings, ctx);
    } catch (error) {
      throw withoutTheKey(error, settings);
    }
  };
}

function withoutTheKey(error: unknown, settings: Record<string, unknown>): unknown {
  const key = settings.api_key;
  if (typeof key !== 'string' || !(error instanceof Error)) return error;
  if (error instanceof SlotRefusal) return new SlotRefusal(error.code, withoutKey(error.message, key), error.data);
  return new Error(withoutKey(error.message, key));
}

/** The install's settings read as a read reads them, with no request: the host hands them to the module at `connect` and `check`. */
export function checkInstall(settings: Record<string, unknown>): void {
  try {
    readInstall(settings);
  } catch (error) {
    throw withoutTheKey(error, settings);
  }
}

export { DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_OUTPUT_TOKENS, DEFAULT_MODEL, DEFAULT_REQUEST_TIMEOUT_MS, DEFAULT_TOKENS_PER_PAGE };
