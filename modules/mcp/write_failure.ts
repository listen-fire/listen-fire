// What a failed call to a tool that changes things is reported as. A person
// deciding whether to run again needs one of two answers: it did nothing
// (running again is safe), or it may have been done (running again may do it
// twice). The call is "may have applied" unless it provably did not reach the
// work, so a failure the module does not recognise is the cautious answer.

import { RetriesExhaustedError, isPolicyRefusal, neverConnected } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { McpHttpError } from './mcp_http';

export type WriteOutcome = 'not_applied' | 'may_have_applied';

/** JSON-RPC's own refusals of a request (parse error, invalid request, method not found, invalid params): the server did not run the tool. */
const PROTOCOL_REFUSALS = new Set([-32700, -32600, -32601, -32602]);

/** `reached`: an earlier attempt of the same call failed in a way that may have reached the work (a 503 the module then waited out). */
export function writeOutcomeOf(error: unknown, options: { reached: boolean }): WriteOutcome {
  if (error instanceof WriteMayHaveAppliedError) return 'may_have_applied';
  if (error instanceof WriteNotAppliedError) return 'not_applied';
  if (options.reached) return 'may_have_applied';
  if (isPolicyRefusal(error) || neverConnected(error)) return 'not_applied';
  if (error instanceof RetriesExhaustedError) return error.status === 429 ? 'not_applied' : 'may_have_applied';
  if (error instanceof McpHttpError) {
    if (error.rpcCode !== undefined) return PROTOCOL_REFUSALS.has(error.rpcCode) ? 'not_applied' : 'may_have_applied';
    // A 4xx (a redirect, 401, 404, 422, 429) is the server saying it did not take the request; a 408 is only a clock that ran out.
    if (error.status !== undefined) return error.status >= 300 && error.status < 500 && error.status !== 408 ? 'not_applied' : 'may_have_applied';
  }
  return 'may_have_applied';
}

/** The error a write's caller sees: the outcome in its type, the message as the connection worded it. */
export function writeFailure(message: string, outcome: WriteOutcome, cause: unknown): WriteNotAppliedError | WriteMayHaveAppliedError {
  return outcome === 'not_applied'
    ? new WriteNotAppliedError(`${message}; the write was not applied`, { cause })
    : new WriteMayHaveAppliedError(`${message}; the write may have been applied, so it was not sent again`, { cause });
}
