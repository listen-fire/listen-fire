// Jev (Typesafe AI): a non-generative judge. A request carries a `state` and
// typed questions; Jev answers each with a probability rather than text to
// parse. The wire shapes, the retry policy and the request model are the
// platform's client's (lf-platform apps/api/src/lib/jev/client.ts); the
// request goes through the host's fetch, so the host sees and limits it.

import { z } from 'zod';

import { RetriesExhaustedError } from 'module-kit/retry_fetch';

export const DEFAULT_JEV_BASE_URL = 'https://api.typesafe.ai/v1';
const REQUEST_MODEL = 'jev-latest';

/**
 * Jev's listed price: $0.042 per million input tokens, output free (the
 * Jev evaluation of 2026-09-17, from Jev's own docs). The platform's price
 * table has no Jev line yet, so this is the one figure in either repository.
 */
export const JEV_PRICE_PER_MILLION_INPUT_TOKENS = 0.042;

/**
 * Jev accepts about 31.7k input tokens and refuses about 39k. A request is
 * measured before it is sent at one token per three bytes of its JSON, which
 * overcounts English (about four), so a request this lets through is under
 * Jev's ceiling.
 */
export const JEV_MAX_INPUT_TOKENS = 30_000;
const BYTES_PER_TOKEN_ESTIMATE = 3;

const noulAnswerSchema = z.object({ type: z.literal('noul'), noul: z.number() });
const choiceAnswerSchema = z.object({
  type: z.literal('choice'),
  choice: z.string(),
  confidence: z.number(),
  probabilities: z.record(z.string(), z.number()),
});
const answerSchema = z.discriminatedUnion('type', [choiceAnswerSchema, noulAnswerSchema]);
const responseSchema = z.object({
  model: z.string(),
  answers: z.record(z.string(), answerSchema),
  usage: z.object({ input_tokens: z.number(), output_tokens: z.number() }).optional(),
});

export type JevQuestion =
  | { type: 'noul'; instructions: string }
  /** Each criterion's value describes its option to Jev. */
  | { type: 'choice'; instructions: string; criteria: Record<string, string | null> };

export type JevAnswer = z.infer<typeof answerSchema>;

export interface JevReply {
  answers: Record<string, JevAnswer>;
  costMicrodollars: number;
}

export interface JevEndpoint {
  apiKey: string;
  baseUrl: string;
}

/**
 * The credential's fields as an endpoint, refusing by name when there is no key.
 * The address the host gives (`baseUrlOverride`: what `modules test` and an
 * embedder set) wins over the credential's `baseUrl`, which wins over Jev's own.
 */
export function endpointOf(fields: Readonly<Record<string, string | undefined>>, baseUrlOverride?: string): JevEndpoint {
  const apiKey = fields.apiKey?.trim();
  if (apiKey === undefined || apiKey === '') {
    throw new Error('@lf/jev has no API key: add a credential with `listen-fire credential add --module @lf/jev <name>`');
  }
  const chosen = [baseUrlOverride, fields.baseUrl].map((address) => address?.trim()).find((address) => address !== undefined && address !== '');
  return { apiKey, baseUrl: (chosen ?? DEFAULT_JEV_BASE_URL).replace(/\/+$/, '') };
}

/** The request's size in tokens, estimated high (see `JEV_MAX_INPUT_TOKENS`). */
export function estimatedTokens(body: string): number {
  return Math.ceil(new TextEncoder().encode(body).length / BYTES_PER_TOKEN_ESTIMATE);
}

/** Microdollars for a call that read `inputTokens`, never zero: every call counts against the cap. */
export function costOf(inputTokens: number): number {
  return Math.max(1, Math.ceil(inputTokens * JEV_PRICE_PER_MILLION_INPUT_TOKENS));
}

/**
 * Ask Jev `questions` over `state`. `options.fetch` is the one that retries
 * (see `jevModuleWith`): a rate limit, an overload, a server error or a lost
 * connection is sent again, waiting as long as Jev asks. Anything else Jev
 * refuses fails at once, since asking again would be refused again.
 */
export async function askJev(
  input: { state: unknown; questions: Record<string, JevQuestion>; caller: string },
  options: { endpoint: JevEndpoint; fetch: typeof fetch },
): Promise<JevReply> {
  const body = JSON.stringify({ model: REQUEST_MODEL, state: input.state, questions: input.questions });
  const tokens = estimatedTokens(body);
  if (tokens > JEV_MAX_INPUT_TOKENS) {
    throw new Error(
      `${input.caller}: the subject and question come to about ${tokens} tokens, over the ${JEV_MAX_INPUT_TOKENS} Jev reads. ` +
        'Pass less: the fields that matter, or one piece of a long text (Text.chunks).',
    );
  }
  let response: Response;
  try {
    response = await options.fetch(`${options.endpoint.baseUrl}/systemone`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${options.endpoint.apiKey}`, 'Content-Type': 'application/json' },
      body,
    });
  } catch (error) {
    if (error instanceof RetriesExhaustedError) {
      throw new Error(`Jev is overloaded or not answering after ${error.attempts} tries: ${error.message}`, { cause: error });
    }
    throw error;
  }
  if (response.ok) return replyOf(await response.json(), tokens);
  const text = await response.text().catch(() => '');
  if (response.status === 401 || response.status === 403) {
    throw new Error(`Jev refused the API key (${response.status}): check the apiKey of the @lf/jev credential. ${text}`.trim());
  }
  throw new Error(`Jev refused the request (${response.status}): ${text}`);
}

function replyOf(raw: unknown, estimated: number): JevReply {
  const parsed = responseSchema.safeParse(raw);
  if (!parsed.success) throw new Error(`Jev answered something this module does not read: ${parsed.error.message}`);
  // Jev's own count when it gives one; the estimate otherwise, so an
  // unreported call is not counted as free.
  const inputTokens = parsed.data.usage?.input_tokens ?? estimated;
  return { answers: parsed.data.answers, costMicrodollars: costOf(inputTokens) };
}
