// One model call, as the batched extraction and the movement engine make it:
// what is asked, of which model, and what comes back.

import type { Effort, TierModel } from '../../../movement_engine/ai_tiers';

/** Result of one LLM call. */
export interface LlmCallResult {
  /** Pre-parsed JSON body. The phases module validates against the
   *  synthetic schema. */
  parsedJson: unknown;
  /** The reply as the model wrote it, before parsing repaired anything —
   *  what an observer needs when the parsed body does not explain why the
   *  schema rejected it. Optional: a client that has already thrown the
   *  text away (and every test stub) simply omits it, and observers fall
   *  back to the parsed body. Never persisted except on an anomaly. */
  rawText?: string;
  /** Present when the client got its answer only by asking less deeply than the
   *  caller said: the first attempt spent its whole output ceiling thinking and
   *  wrote nothing. The answer in hand is the cheaper one, and an observer has
   *  to be able to see that rather than infer it from a thin reply. */
  effortSteppedDown?: { from: string; to: string };
  /**
   * Continuation turns the client spent: the answer ran past the model's
   * output ceiling, and the partial text was fed back with "continue where you
   * left off" until it finished. The stitched answer PARSES, so nothing
   * downstream can tell it happened — and a continued answer routinely drops
   * the records at the end of what it read. Present only when one ran.
   */
  continuations?: number;
}

/** One block of the user turn. `cacheBreakpoint` ends the cacheable prefix
 *  here; a provider without explicit breakpoints keeps the order and drops
 *  the marker. */
export interface ExtractCallBlock {
  text: string;
  cacheBreakpoint?: true;
}

export interface ExtractCallLlmInput {
  system: string;
  blocks: ExtractCallBlock[];
  label: string;
  model: TierModel;
  effort?: Effort;
  maxTokens?: number;
  /** The run the call is made for, when the host serving it knows it: a models module is told it. */
  runId?: string;
}

/** Tokens one call spent, as the provider counts them. */
export interface ExtractCallUsage {
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
}

export interface ExtractCallLlmResult extends LlmCallResult {
  usage?: ExtractCallUsage;
}

/** The extraction call's model client: its user turn is blocks. Tests inject
 *  a stub. */
export interface ExtractCallLlmClient {
  call(input: ExtractCallLlmInput): Promise<ExtractCallLlmResult>;
}
