// What a failed call to a tool that changes things is reported as. A person
// deciding whether to run again needs one of two answers: it did nothing
// (running again does it once), or it may have been done (running again may do it
// twice). The call is "may have applied" unless it provably did not reach the
// work, so a failure the module does not recognise is the cautious answer.

import { RetriesExhaustedError, endedByHost, isLimitReached, isPolicyRefusal, neverConnected } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { McpHttpError } from './mcp_http';

export type WriteOutcome = 'not_applied' | 'may_have_applied';

/**
 * How far one tool call got, the one fact a failed write is judged by: never
 * handed to the host; handed, but no attempt can have reached the work; or an
 * attempt may have reached it. It only moves forward, and once an attempt may
 * have reached the work the call is sent no more and can only end applied or
 * may have applied.
 */
export type Reach = 'not sent' | 'not processed' | 'may have reached';

/** JSON-RPC's own refusals of a request (parse error, invalid request, method not found, invalid params): the server did not run the tool. */
const PROTOCOL_REFUSALS = new Set([-32700, -32600, -32601, -32602]);

/** A status by which the server says it did not process the request: a 4xx
 *  other than 408 (a 408 is only a clock that ran out), or a 307 or 308 (the
 *  request is to be made again elsewhere, unchanged). Any other 3xx may come
 *  after the server handled a post (post, then redirect). */
export function turnedAway(status: number): boolean {
  return status === 307 || status === 308 || (status >= 400 && status < 500 && status !== 408);
}

/**
 * What one attempt of a tool call, handed to the host, tells of the work: a
 * 2xx is an answer the call goes on to read, so it says nothing here; a status
 * that turns the request away, a connection never made, and a refusal by the
 * host's policy or limits say it was not reached; any other status or failure
 * may have reached it. A host that ended the request is left to the kit's own
 * verdict on that attempt, which the classifier reads next.
 */
export function attemptReach(result: { status: number } | { error: unknown }): Reach {
  if ('status' in result) return result.status === 429 || turnedAway(result.status) || (result.status >= 200 && result.status < 300) ? 'not processed' : 'may have reached';
  const { error } = result;
  if (neverConnected(error) || isPolicyRefusal(error) || isLimitReached(error) || endedByHost(error)) return 'not processed';
  return 'may have reached';
}

/** The outcome of a failed write: may have applied the moment any attempt may have reached the work, whatever the last one met; else by what failed. */
export function writeOutcomeOf(error: unknown, options: { reach: Reach }): WriteOutcome {
  if (options.reach === 'may have reached') return 'may_have_applied';
  if (error instanceof WriteMayHaveAppliedError) return 'may_have_applied';
  if (error instanceof WriteNotAppliedError) return 'not_applied';
  if (isPolicyRefusal(error) || neverConnected(error)) return 'not_applied';
  if (error instanceof RetriesExhaustedError) return error.status === 429 ? 'not_applied' : 'may_have_applied';
  if (error instanceof McpHttpError) {
    if (error.rpcCode !== undefined) return PROTOCOL_REFUSALS.has(error.rpcCode) ? 'not_applied' : 'may_have_applied';
    if (error.status !== undefined) return turnedAway(error.status) ? 'not_applied' : 'may_have_applied';
  }
  return 'may_have_applied';
}

/** The error a write's caller sees: the outcome in its type, the message as the connection worded it. */
export function writeFailure(message: string, outcome: WriteOutcome, cause: unknown): WriteNotAppliedError | WriteMayHaveAppliedError {
  return outcome === 'not_applied'
    ? new WriteNotAppliedError(`${message}; the write was not applied`, { cause })
    : new WriteMayHaveAppliedError(`${message}; the write may have been applied, so it was not sent again`, { cause });
}
