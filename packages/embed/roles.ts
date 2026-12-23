// The engine's own objects over a role component: what the models, judge, files and OCR roles answer, made
// the shapes a Node host hands the engine (an extraction's model client, the judge of an identity question,
// a file store, a reader of scans). They send what `listen-fire` sends the same role and refuse what it
// refuses (`crates/lf/src/llm_calls.rs`, `crates/lf/src/remote_slots.rs`, `crates/lf/src/files_role.rs`), so a
// program reads the same answer in either host.

import { AsyncLocalStorage } from 'node:async_hooks';
import { randomUUID } from 'node:crypto';

import { BUDGET_SPENT_MESSAGE, type CostLine, type FileRef } from 'engine-contracts';
import {
  JudgeArbitrateAnswer,
  MODELS_PRICES_METHOD,
  ModelsCallAnswer,
  ModelPrice,
  OCR_PRICES_METHOD,
  OcrReadAnswer,
  isFreePrice,
  type ModelPriceShape,
  type ModelsCallAnswerShape,
  type ModelsCallBlockShape,
} from 'engine-contracts/slots';
import type { HostDoorModelAnswerShape, HostModelRequestShape } from 'engine-contracts/protocol';
import { CHUNK_BYTES, type AnsweringHost, type ModuleFileStore, type ModuleOcrRead } from 'module-kit';
import type { HostModels } from 'module-kit/component_host';
import { OLDER_KIT_CODE } from 'module-kit/component_imports';
import type { RoleComponent } from 'module-kit/component_role_host';
import type { EngineHost } from 'movement-engine/public/host';
import { SlotRefused } from 'movement-engine/public/module-wire';
import {
  assertRunBudget,
  BudgetExhausted,
  claudeModelId,
  hasCapability,
  isBudgetExhausted,
  isModelName,
  metered,
  parseJsonReply,
  remainingRunBudget,
  reportRunCostLine,
  type ExtractCallLlmInput,
} from 'movement-engine/public/models';
import { runIdOfSegment, type ExtractCallModelClient } from 'movement-engine/public/embed';

/** The ceiling of one reply when the caller names none, and the continuations a cut off reply is given (`crates/lf/src/llm_calls.rs`). */
const REPLY_MAX_TOKENS = 32_000;
const REPLY_MAX_CONTINUATIONS = 5;

const nameOf = (role: RoleComponent): string => role.package ?? role.manifest.name;

/** What a role's failure says, as the tool says it: a module's refusal is its own sentence after the module and the method; the host's own refusal (a module built against an older kit) names the module already, so it stands alone. */
function said(role: RoleComponent, method: string, error: unknown): string {
  if (error instanceof SlotRefused) return error.code === OLDER_KIT_CODE ? error.reason : `${nameOf(role)}: ${method}: ${error.reason}`;
  return `${nameOf(role)}: ${error instanceof Error ? error.message : String(error)}`;
}

/** The role's own failure, said with its name in front. A budget refusal is the run's, not the module's. */
function named(role: RoleComponent, method: string, error: unknown): Error {
  if (isBudgetExhausted(error)) return error;
  return new Error(said(role, method, error), { cause: error });
}

async function called(role: RoleComponent, method: string, params: Record<string, unknown>): Promise<unknown> {
  try {
    return await role.call(method, params);
  } catch (error) {
    throw named(role, method, error);
  }
}

/** The most one cost line may be, in microdollars: a million dollars (`crates/lf/src/remote_slots.rs`). */
const COST_LINE_MOST = 1_000_000_000_000;

/**
 * A module's `cost`, read as the tool reads it (`checked_cost_lines`): every line or the whole refused, a line
 * with no label, or whose microdollars are no number, are negative or are over the most one line may be, is
 * malformed; a fractional line is rounded; none reported is no cost.
 */
function checkedCost(cost: unknown): { lines: Array<{ label: string; microdollars: number }> } | { why: string } {
  if (cost === undefined) return { lines: [] };
  if (!Array.isArray(cost)) return { why: 'a malformed cost: not a list of { microdollars, label } lines' };
  const lines: Array<{ label: string; microdollars: number }> = [];
  for (const line of cost) {
    const member = (name: string): unknown => (typeof line === 'object' && line !== null && name in line ? line[name] : undefined);
    const label = member('label');
    if (typeof label !== 'string') return { why: 'a malformed cost: a line with no label' };
    const microdollars = member('microdollars');
    if (typeof microdollars !== 'number') return { why: 'a malformed cost: a line whose microdollars are not a number' };
    if (!Number.isFinite(microdollars) || microdollars > COST_LINE_MOST) {
      return { why: `a malformed cost: a line of more than ${COST_LINE_MOST} microdollars, the most one cost line may be` };
    }
    if (microdollars < 0) return { why: 'a malformed cost: a line of negative microdollars' };
    lines.push({ label, microdollars: Math.round(microdollars) });
  }
  return { lines };
}

/** A module's answer with its `cost` checked and rounded as the tool does, or why it is malformed. An answer that is no object is left to its shape check. */
function withCheckedCost(answered: unknown): { answered: unknown } | { why: string } {
  if (typeof answered !== 'object' || answered === null || Array.isArray(answered)) return { answered };
  const checked = checkedCost('cost' in answered ? answered.cost : undefined);
  return 'why' in checked ? checked : { answered: { ...answered, cost: checked.lines } };
}

function shapeRefusal(role: RoleComponent, method: string, answered: unknown, shape: string): Error {
  return new Error(`${nameOf(role)}: ${method} answered ${JSON.stringify(answered)?.slice(0, 300) ?? 'nothing'}, not ${shape}`);
}

// ── Models ──────────────────────────────────────────────────────────────────

const ALIASES = ['opus', 'opus5', 'sonnet', 'haiku'] as const;
const isAlias = (name: string): name is (typeof ALIASES)[number] => ALIASES.some((alias) => alias === name);

/** The name a models module is asked for: a chat model's registry name as it is, a tier's alias as the model it means (the tool takes no other, `crates/lf/src/models.rs`). */
function wireModel(name: string): string {
  if (isModelName(name) && hasCapability(name, 'chat')) return name;
  if (isAlias(name)) return claudeModelId(name);
  // As `crates/lf/src/llm_calls.rs` `asked_call` words it.
  throw new Error(`model ${name} is not a model a call names`);
}

interface ModelCall {
  label: string;
  system: string;
  userMessage: string;
  blocks?: ModelsCallBlockShape[];
  model: string;
  effort?: 'low' | 'medium' | 'high' | 'xhigh';
  maxTokens: number;
  runId?: string;
}

/** The run whose judgment is being served, for the model calls its judge asks (`asked`), which the judge's module asks from inside the call. */
const judgingFor = new AsyncLocalStorage<string | undefined>();

/** A cost line's source as the engine counts it: the module's own label, which names `model:<model>`. */
const lineOf = ({ label, microdollars }: { label: string; microdollars: number }): CostLine => ({ source: label, microdollars });

const continuations = (count: number): string => `${count} continuation${count === 1 ? '' : 's'}`;

function truncation(call: ModelCall, answered: ModelsCallAnswerShape): Error {
  // The wording of the extraction's own failure in either host, so a program's `fail` reads the same.
  return new Error(
    `Extraction '${call.label}' produced no complete answer: the model hit the ${call.maxTokens}-token output ceiling and was still truncated after ${continuations(answered.continuations ?? 0)} (EXTRACTION_OUTPUT_BUDGET off).`,
  );
}

/** The least a call can cost (`crates/lf/src/llm_calls.rs` `input_floor`): its prompt's characters at four a token, at the model's input rate (microdollars a token). */
function inputFloor(call: ModelCall, price: ModelPriceShape): number {
  return Math.floor(([...call.system].length + [...call.userMessage].length) / 4) * price.input;
}

/**
 * A published price table as listen-fire reads it (`crates/lf/src/models.rs` `price_table_of`, `Price::of_js`): a row
 * that is not a price (a rate missing, negative or not a number) is skipped, the rows that are prices hold, and an
 * answer with no table of rows is an empty table. A cache rate given as null is no rate.
 */
function priceTableOf(answered: unknown): Record<string, ModelPriceShape> {
  const rows = isRecord(answered) && isRecord(answered['prices']) ? answered['prices'] : {};
  return Object.fromEntries(
    Object.entries(rows).flatMap(([name, row]) => {
      const given = isRecord(row) ? Object.fromEntries(Object.entries(row).filter(([field, rate]) => !(rate === null && (field === 'cacheRead' || field === 'cacheCreation')))) : row;
      const price = ModelPrice.safeParse(given);
      return price.success ? [[name, price.data]] : [];
    }),
  );
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function modelsClient(role: RoleComponent) {
  let prices: Promise<Record<string, ModelPriceShape>> | undefined;
  /** What the module publishes it charges, read once; empty when it publishes none. A read that failed is made again at the next call. */
  const priced = (): Promise<Record<string, ModelPriceShape>> => {
    if (!role.manifest.methods.includes(MODELS_PRICES_METHOD)) return Promise.resolve({});
    const read = (prices ??= called(role, MODELS_PRICES_METHOD, {}).then(priceTableOf));
    read.catch(() => {
      if (prices === read) prices = undefined;
    });
    return read;
  };

  /**
   * One `models.call`, refused as `listen-fire` refuses it, in its order (`answer_by_module`). A run past its budget is
   * refused before the module is asked. The tool's price floor is held to `left`, what the call may still spend (the
   * engine's own call: what its meter has left; a module's ask: what the ask carries; null for no cap): an ask whose
   * prompt alone, at the module's published input price, costs more is refused (`BudgetExhausted`) before the module
   * is asked. An answer that spent tokens and reports no cost is refused, unless the module prices the model at nothing.
   */
  return async function ask(call: ModelCall, left: number | null | undefined): Promise<ModelsCallAnswerShape> {
    assertRunBudget();
    // Read before the call, as the tool reads it: a failure to read them is then a failure before any vendor was asked, so no billed cost is lost with it.
    const price = (await priced())[call.model];
    if (price !== undefined && typeof left === 'number' && inputFloor(call, price) > left) throw new BudgetExhausted([]);
    const answered = await called(role, 'models.call', {
      label: call.label,
      system: call.system,
      userMessage: call.userMessage,
      model: call.model,
      ...(call.effort !== undefined ? { effort: call.effort } : {}),
      maxTokens: call.maxTokens,
      maxContinuations: REPLY_MAX_CONTINUATIONS,
      ...(call.blocks !== undefined ? { blocks: call.blocks } : {}),
      ...(call.runId !== undefined ? { runId: call.runId } : {}),
    });
    const checked = withCheckedCost(answered);
    if ('why' in checked) throw new Error(`${nameOf(role)}: models.call answered ${checked.why}`);
    const parsed = ModelsCallAnswer.safeParse(checked.answered);
    if (!parsed.success) throw shapeRefusal(role, 'models.call', answered, '{ text, cost, usage: { inputTokens, outputTokens } }');
    const { usage, cost } = parsed.data;
    const tokens = usage.inputTokens + usage.outputTokens + (usage.cacheReadTokens ?? 0) + (usage.cacheCreationTokens ?? 0);
    // Refused rather than let through with a warning: a call the cap counts as free is a cap that no longer holds.
    if (tokens > 0 && cost.reduce((sum, line) => sum + line.microdollars, 0) === 0 && !(price !== undefined && isFreePrice(price))) {
      throw new Error(
        `${nameOf(role)}: models.call answered ${tokens} tokens spent on ${call.model} and no cost: a priced call reports what it cost (docs/contracts/models-slot.md), and an answer the run's cost cap cannot count is refused`,
      );
    }
    return parsed.data;
  };
}

/**
 * The engine's extraction model client over a models role, and the answer to the models door a judge's
 * module asks (`asked`). Both send `models.call` and make listen-fire's two price checks against what the call
 * being served has left (`modelsClient`), and both refuse a reply the module says is still cut off after its
 * continuations (the cost is charged to the meter first, and rides the failure to the engine's ledger:
 * `withSpendMeter`'s `PricedCallFailed`). `asked` charges each call's cost to the call being served and answers
 * none, since a judge handed its cost could report it again.
 */
export function modelsOverRole(role: RoleComponent): { extractCall: ExtractCallModelClient; asked: AnsweringHost } {
  const ask = modelsClient(role);
  return {
    extractCall: {
      async call(input: ExtractCallLlmInput) {
        const call: ModelCall = {
          label: input.label,
          system: input.system,
          // Which the module reads when it takes no blocks: the pieces concatenated, as the contract says.
          userMessage: input.blocks.map((block) => block.text).join(''),
          blocks: input.blocks.map((block) => ({ text: block.text, ...(block.cacheBreakpoint ? { cacheBreakpoint: true } : {}) })),
          model: claudeModelId(input.model),
          ...(input.effort !== undefined ? { effort: input.effort } : {}),
          maxTokens: input.maxTokens ?? REPLY_MAX_TOKENS,
          ...(input.runId !== undefined ? { runId: input.runId } : {}),
        };
        const answered = await ask(call, remainingRunBudget());
        const cost = answered.cost.map(lineOf);
        if (answered.truncated === true) {
          // Charged to the call's meter before the failure: `metered` hands the failure on with the meter's lines (`PricedCallFailed`),
          // which the host answers the engine as `{ error, cost }`, as listen-fire answers a reply cut short.
          cost.forEach(reportRunCostLine);
          throw truncation(call, answered);
        }
        return {
          parsedJson: parseJsonReply(answered.text, { label: input.label, prompt: call.userMessage }),
          rawText: answered.text,
          usage: {
            inputTokens: answered.usage.inputTokens,
            outputTokens: answered.usage.outputTokens,
            cacheReadTokens: answered.usage.cacheReadTokens ?? 0,
            cacheCreationTokens: answered.usage.cacheCreationTokens ?? 0,
          },
          ...(answered.continuations !== undefined && answered.continuations > 0 ? { continuations: answered.continuations } : {}),
          ...(answered.effortSteppedDown !== undefined ? { effortSteppedDown: answered.effortSteppedDown } : {}),
          cost,
        };
      },
    },
    async asked(request) {
      const call = doorCall(request);
      const runId = judgingFor.getStore();
      const answered = await ask(runId !== undefined ? { ...call, runId } : call, remainingRunBudget());
      answered.cost.map(lineOf).forEach(reportRunCostLine);
      if (answered.truncated === true) throw truncation(call, answered);
      return doorAnswer(request, answered);
    },
  };
}

/** A models door's ask as the `models.call` `listen-fire` sends for it. */
function doorCall(request: HostModelRequestShape): ModelCall {
  return {
    label: request.label,
    // A schema is asked for in words and the reply read as JSON, as `listen-fire` does.
    system:
      request.schema === undefined
        ? request.system
        : `${request.system}\n\nAnswer with one JSON value matching this JSON schema, and nothing else:\n${JSON.stringify(request.schema)}`,
    userMessage: request.userMessage,
    model: wireModel(request.model ?? 'sonnet'),
    ...(request.effort !== undefined ? { effort: request.effort } : {}),
    maxTokens: REPLY_MAX_TOKENS,
  };
}

/** What the models door answers an ask, without its cost. */
function doorAnswer(request: HostModelRequestShape, answered: ModelsCallAnswerShape): HostDoorModelAnswerShape {
  return {
    text: answered.text,
    ...(request.schema !== undefined ? { data: parseJsonReply(answered.text, { label: request.label, prompt: request.userMessage }) } : {}),
    usage: answered.usage,
  };
}

/**
 * The models a product lends a module that declares `models` (`moduleHost.models`), over a models role: each ask
 * is the `models.call` the judge door sends, refused as that door refuses it, and answered with what it cost.
 * It makes listen-fire's door's two price checks, in its order: an ask whose prompt alone, at the role's published
 * input price, costs more than the ask's budget leaves is answered the budget's refusal before the role is asked;
 * an answer that spent tokens and reports no cost is refused, unless the role prices the model at nothing.
 * The host charges nothing itself: the module carries the cost on its call's answer, so the run is charged once.
 * A reply still cut off fails the ask, and what it cost reaches no run: the door's answer carries a cost only
 * beside a reply or the budget's refusal.
 */
export function hostModelsOverRole(role: RoleComponent): HostModels {
  const ask = modelsClient(role);
  return async (request) => {
    const call = doorCall(request);
    let answered: ModelsCallAnswerShape;
    try {
      answered = await ask(request.runId !== undefined ? { ...call, runId: request.runId } : call, request.budget?.remainingMicrodollars);
    } catch (error) {
      // Refused before the role was asked, so it spent nothing: what the meter around it holds is the run's, not this ask's.
      if (isBudgetExhausted(error)) return { error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE }, cost: [] };
      throw error;
    }
    if (answered.truncated === true) throw truncation(call, answered);
    return { ...doorAnswer(request, answered), cost: answered.cost.map(({ label, microdollars }) => ({ label, microdollars })) };
  };
}

// ── Judge ───────────────────────────────────────────────────────────────────

/**
 * The engine's identity judge over a judge role: each question is a `judge.arbitrate`, served under the
 * question's budget. A judge that cannot be asked (it refuses, or does not answer) answers `judgeUnavailable`
 * with why, so the write reads as not asked.
 */
export function judgeOverRole(role: RoleComponent): EngineHost['llm']['arbitrateEntities'] {
  return (question) =>
    metered(question, async (request) => {
      let answered: unknown;
      try {
        answered = await judgingFor.run(runIdOfSegment(request.segmentId), () =>
          role.call('judge.arbitrate', {
            asserted: request.asserted,
            candidates: request.candidates,
            recordType: request.recordType,
            constraints: request.constraints,
            languageVersion: request.languageVersion,
          }),
        );
      } catch (error) {
        if (isBudgetExhausted(error)) throw error;
        return { index: null, judgeUnavailable: said(role, 'judge.arbitrate', error), cost: [] };
      }
      const checked = withCheckedCost(answered);
      // A cost the module reported malformed is its fault, as a refusal is: the question is not answered, and why is said.
      if ('why' in checked) return { index: null, judgeUnavailable: `${nameOf(role)}: judge.arbitrate answered ${checked.why}`, cost: [] };
      const parsed = JudgeArbitrateAnswer.safeParse(checked.answered);
      if (!parsed.success) throw new Error(`${nameOf(role)}: judge.arbitrate answered outside the judge slot's shape`);
      const { index, judgeUnavailable, cost } = parsed.data;
      return { index, ...(judgeUnavailable !== undefined ? { judgeUnavailable } : {}), cost: cost.map(lineOf) };
    });
}

// ── Files ───────────────────────────────────────────────────────────────────

/** A file through a files module is at most this many bytes (docs/contracts/files-slot.md). */
export const FILES_ROLE_FILE_BYTES = 16_777_216;
const CONTENT_TYPE_BYTES = 255;
const SEGMENT_BYTES = 200;
const EXTENSION_BYTES = 16;

const byteLength = (text: string): number => Buffer.byteLength(text);
const hasControl = (text: string): boolean => /\p{Cc}/u.test(text);
const isPlainName = (part: string): boolean => part !== '' && part !== '.' && part !== '..' && !part.includes('/') && !part.includes('\\') && !hasControl(part);

/** The last part of a file's key: the name a program sees, made one plain name (separators become `_`, control characters go, a long name is cut keeping a short extension). */
function pathSegment(name: string): string {
  const cleaned = [...name].filter((char) => !hasControl(char)).map((char) => (char === '/' || char === '\\' ? '_' : char)).join('');
  if (cleaned === '' || cleaned === '.' || cleaned === '..') return 'file';
  if (byteLength(cleaned) <= SEGMENT_BYTES) return cleaned;
  const dot = cleaned.lastIndexOf('.');
  const extension = dot >= 0 && byteLength(cleaned.slice(dot)) > 1 && byteLength(cleaned.slice(dot)) - 1 <= EXTENSION_BYTES ? cleaned.slice(dot) : '';
  const room = SEGMENT_BYTES - byteLength(extension);
  let stem = '';
  for (const char of cleaned.slice(0, cleaned.length - extension.length)) {
    if (byteLength(stem) + byteLength(char) > room) break;
    stem += char;
  }
  return `${stem}${extension}`;
}

/** Text a module chose, as the tool shows it in a refusal (`crates/lf/src/installed.rs` `shown`): cut at 120 characters, control and invisible direction characters written as `\\u{..}`. */
function shown(text: string): string {
  const characters = [...text];
  const kept = characters.slice(0, 120).map((char) => (isHidden(char) ? `\\u{${char.codePointAt(0)?.toString(16)}}` : char)).join('');
  return characters.length > 120 ? `${kept}…` : kept;
}

const isHidden = (char: string): boolean => hasControl(char) || /[\u061C\u200B-\u200F\u2028\u2029\u202A-\u202E\u2060-\u2064\u2066-\u2069\uFEFF]/u.test(char);

/** The refusal of a file past the cap, in the tool's words (`crates/lf/src/role_contract.rs` `FileTooLarge`). */
const fileTooLarge = (file: string | undefined, bytes: number, most: number): Error =>
  new Error(`${file === undefined ? 'a file' : shown(file)} is ${bytes} bytes; a role module is sent at most ${most} (LF_ROLE_FILE_MAX_BYTES)`);

const BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

/**
 * A byte store over a files role: a file is kept under the key `<tenant>/<uuid>/<name>`, which the host
 * builds and the module is asked by, never a handle of the module's own. A tenant reads only a key under
 * its own name. A file is at most `limits.fileBytes` (default 16 MiB, what a files module is given), whose
 * refusal names the module before it is asked.
 */
export function fileStoreOverRole(role: RoleComponent, limits: { fileBytes?: number } = {}): ModuleFileStore {
  const most = limits.fileBytes ?? FILES_ROLE_FILE_BYTES;

  const keyOf = (tenant: string, file: FileRef): string => {
    const source = file.source;
    if (source === undefined || !('store' in source) || source.store !== 'document') throw new Error('this value names no file this host stores');
    const parts = source.objectUri.split('/');
    if (parts.length !== 3 || parts[0] !== tenant || !parts.every(isPlainName)) throw new Error(`no stored document ${source.objectUri}`);
    return source.objectUri;
  };

  const deleted = async (key: string): Promise<void> => {
    try {
      await role.call('files.delete', { key });
    } catch (error) {
      // A file that is not there is as good as removed.
      if (!(error instanceof SlotRefused && error.code === 'not_found')) throw named(role, 'files.delete', error);
    }
  };

  return {
    async store({ tenant, name, contentType, body }) {
      if (!isPlainName(tenant)) throw new Error(`the tenant ${JSON.stringify(tenant)} is not one plain name, so a file of it cannot be kept under its own folder`);
      if (byteLength(contentType) > CONTENT_TYPE_BYTES) {
        throw new Error(`the content type of the file "${name}" is at most ${CONTENT_TYPE_BYTES} bytes; this one is ${byteLength(contentType)}`);
      }
      if (hasControl(contentType)) throw new Error(`the content type of the file "${name}" holds a control character, such as a line break`);
      const parts: Uint8Array[] = [];
      let size = 0;
      for await (const chunk of body) {
        size += chunk.length;
        if (size > most) throw fileTooLarge(name, size, most);
        parts.push(chunk);
      }
      const key = `${tenant}/${randomUUID()}/${pathSegment(name)}`;
      let answered: unknown;
      try {
        answered = await role.call('files.put', { key, contentType, bytes: Buffer.concat(parts).toString('base64') });
      } catch (error) {
        // The request was sent and no answer came: the store may hold the file, so it is asked to remove it.
        if (error instanceof SlotRefused && error.code === 'may_have_stored') await deleted(key).catch(() => undefined);
        throw named(role, 'files.put', error);
      }
      const answeredKey = typeof answered === 'object' && answered !== null && 'key' in answered ? answered.key : undefined;
      if (answeredKey !== key) {
        await deleted(key).catch(() => undefined);
        throw new Error(
          typeof answeredKey === 'string'
            ? `${nameOf(role)}: files.put answered for the key ${shown(answeredKey)}, not the key it was asked to store, ${shown(key)}`
            : `${nameOf(role)}: files.put answered something other than { key }`,
        );
      }
      return { __brand: 'FileRef', name, contentType, size, source: { store: 'document', objectUri: key } };
    },

    async read({ tenant, file }) {
      const key = keyOf(tenant, file);
      const answered = await called(role, 'files.open', { key });
      const opened = typeof answered === 'object' && answered !== null && 'key' in answered && 'bytes' in answered ? answered : undefined;
      if (opened === undefined || typeof opened.bytes !== 'string') throw new Error(`${nameOf(role)}: files.open answered something other than { key, bytes }`);
      if (opened.key !== key) throw new Error(`${nameOf(role)}: files.open answered for the key ${shown(String(opened.key))}, not the key it was asked for, ${shown(key)}`);
      // The size is read from the base64's length before it is decoded, so bytes past the cap are never decoded.
      const atLeast = Math.max(0, Math.floor(opened.bytes.length / 4) * 3 - 2);
      if (atLeast > most) throw fileTooLarge(key, atLeast, most);
      if (!BASE64.test(opened.bytes)) throw new Error(`${nameOf(role)}: files.open: its bytes are not base64`);
      const bytes = Buffer.from(opened.bytes, 'base64');
      if (bytes.length > most) throw fileTooLarge(key, bytes.length, most);
      if (file.size !== undefined && file.size !== bytes.length) {
        throw new Error(`${nameOf(role)}: files.open answered ${bytes.length} bytes for ${shown(key)}, which was stored as ${file.size}`);
      }
      return (async function* () {
        for (let at = 0; at < bytes.length; at += CHUNK_BYTES) yield bytes.subarray(at, at + CHUNK_BYTES);
      })();
    },

    // Refused, as the tool refuses a file's removal from a files module (`crates/lf/src/documents.rs` `remove`, reached through the
    // files it lends a module): a files module's own deletion is the host's alone, made when a put it may have stored fails.
    async remove({ file }) {
      const source = file.source;
      if (source === undefined || !('store' in source) || source.store !== 'document') return;
      throw new Error(`the files module has no delete yet, so the file ${source.objectUri} is left in it`);
    },
  };
}

// ── OCR ─────────────────────────────────────────────────────────────────────

/**
 * A reader of scans over an OCR role: the text of a file with no text layer, the pages read, and what the read cost (as
 * `ocr:<the module's label>`). It makes the tool's checks, in its order: a run past its budget is refused before the
 * module is asked; a file past the cap (`limits.fileBytes`, default 16 MiB) before one byte is sent; an answer that read
 * pages at no cost is refused unless the module publishes a price of nothing per page. What a module's refusal says the
 * vendor billed is charged to the meter before the refusal is raised, and rides the failure out of the meter
 * (`PricedCallFailed`) to the run's ledger. The tool's floor, the least a read can cost refused against what the run
 * has left, is ported with one page: the tool counts a PDF's pages and this host cannot.
 */
export function ocrOverRole(
  role: RoleComponent,
  limits: { fileBytes?: number } = {},
): { read(input: ModuleOcrRead): Promise<{ text: string; pages: number; cost: CostLine[] }> } {
  const most = limits.fileBytes ?? FILES_ROLE_FILE_BYTES;
  let perPage: Promise<number | undefined> | undefined;
  /** The module's price of a page in dollars, read once; undefined when it publishes none. A read that failed is made again at the next call. */
  const priced = (): Promise<number | undefined> => {
    if (!role.manifest.methods.includes(OCR_PRICES_METHOD)) return Promise.resolve(undefined);
    const read = (perPage ??= called(role, OCR_PRICES_METHOD, {}).then((answered) => {
      const price = typeof answered === 'object' && answered !== null && 'perPage' in answered ? answered.perPage : undefined;
      if (typeof price !== 'number' || !Number.isFinite(price) || price < 0) throw shapeRefusal(role, OCR_PRICES_METHOD, answered, '{ perPage }');
      return price;
    }));
    read.catch(() => {
      if (perPage === read) perPage = undefined;
    });
    return read;
  };
  const lineOfOcr = ({ label, microdollars }: { label: string; microdollars: number }): CostLine => ({ source: `ocr:${label}`, microdollars });

  return {
    async read({ bytes, contentType, name, label }) {
      assertRunBudget();
      const remaining = remainingRunBudget();
      if (remaining !== null) {
        // The tool counts a PDF's pages (`crates/lf/src/pdf_text.rs`) and reads an image as one; this host has no PDF reader, so it uses 1, the least a read is always, and the check refuses less than the tool does.
        const pages = 1;
        if (pages * ((await priced()) ?? 0) * 1_000_000 > remaining) throw new BudgetExhausted([], 'OCR read');
      }
      if (bytes.length > most) throw fileTooLarge(name, bytes.length, most);
      let answered: unknown;
      try {
        answered = await role.call('ocr.read', {
          bytes: Buffer.from(bytes).toString('base64'),
          contentType,
          ...(name !== undefined ? { name } : {}),
          label,
        });
      } catch (error) {
        // What the vendor billed for a read that then failed is charged to the meter, whose lines ride the failure to the run. Only the module's own refusal says it, and a cost it reports malformed is the module's fault.
        if (error instanceof SlotRefused && error.code !== OLDER_KIT_CODE) {
          const data: unknown = error.data;
          const spent = checkedCost(typeof data === 'object' && data !== null && 'cost' in data ? data.cost : undefined);
          if ('why' in spent) throw new Error(`${nameOf(role)}: ocr.read refused with ${spent.why}`, { cause: error });
          spent.lines.map(lineOfOcr).forEach(reportRunCostLine);
        }
        throw named(role, 'ocr.read', error);
      }
      const checked = withCheckedCost(answered);
      if ('why' in checked) throw new Error(`${nameOf(role)}: ocr.read answered ${checked.why}`);
      const parsed = OcrReadAnswer.safeParse(checked.answered);
      if (!parsed.success) throw shapeRefusal(role, 'ocr.read', answered, '{ text, pages, cost }');
      const { text, pages } = parsed.data;
      const cost = parsed.data.cost.map(lineOfOcr);
      if (pages > 0 && cost.reduce((sum, line) => sum + line.microdollars, 0) === 0 && (await priced()) !== 0) {
        throw new Error(
          `${nameOf(role)}: ocr.read answered ${pages} pages read and no cost: a read reports what it cost (docs/contracts/ocr-slot.md), and an answer the run's cost cap cannot count is refused`,
        );
      }
      return { text, pages, cost };
    },
  };
}

// ── A role module, ready for createEmbeddedHost ─────────────────────────────

/**
 * A module that fills a role, as `createEmbeddedHost` takes it beside the adapter and plugin modules (`modules`):
 * the engine's object over it, named by its written name (`models=@lf/anthropic`). `loadInstalledModules` answers
 * one for each role module its `roles` names; `packagedRole` makes one from a role component a product loaded itself.
 * A models role also answers a judge's asks (`asked`, which charges each ask to the run being judged) and lends
 * the components that declare `models` (`hostModels`, which answers each ask with its cost).
 */
export type PackagedRole =
  | { role: 'models'; package: string; extractCall: ExtractCallModelClient; asked: AnsweringHost; hostModels: HostModels }
  | { role: 'judge'; package: string; arbitrateEntities: EngineHost['llm']['arbitrateEntities'] }
  | { role: 'files'; package: string; fileStore: ModuleFileStore }
  | { role: 'ocr'; package: string; ocr: ReturnType<typeof ocrOverRole> };

/** The role component as `createEmbeddedHost` takes it. A judge that declares `models` was loaded with its `models` (`loadRoleBytes`). */
export function packagedRole(component: RoleComponent): PackagedRole {
  const name = nameOf(component);
  switch (component.role) {
    case 'models':
      return { role: 'models', package: name, ...modelsOverRole(component), hostModels: hostModelsOverRole(component) };
    case 'judge':
      return { role: 'judge', package: name, arbitrateEntities: judgeOverRole(component) };
    case 'files':
      return { role: 'files', package: name, fileStore: fileStoreOverRole(component) };
    case 'ocr':
      return { role: 'ocr', package: name, ocr: ocrOverRole(component) };
    default:
      return component.role satisfies never;
  }
}

/** What a model call meets when nothing fills the models role, in listen-fire's words (`crates/lf/src/llm_calls.rs` `MODELS_ROLE_EMPTY`). */
export const MODELS_ROLE_EMPTY =
  'nothing fills the models role, so no model can be asked: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" } (MODELS_ROLE_EMPTY)';
