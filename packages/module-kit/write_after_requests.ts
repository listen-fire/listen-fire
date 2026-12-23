// Which calls may have changed the vendor when they failed, for the two rules
// that ask it. Each list is the one listen-fire uses for the same rule, so
// they differ.
//
// After a budget refusal, one decision for both transports: a write that sent
// its vendor a request and then had a model ask refused because the run's
// budget is spent may have landed, and a resumed run would send it again. A
// write refused before it sent any request is known not to have landed, and
// keeps its budget refusal.
//
// After the host cut a file read short (`crates/lf/src/protocol.rs`): the
// writes and the event subscriptions, since the module may have sent the short
// file on before it failed.

import type { MethodName } from 'engine-contracts';

const WRITES = ['createRecord', 'updateRecord', 'deleteRecord', 'linkRecords', 'unlinkRecords'] satisfies MethodName[];

const WRITE_METHODS: ReadonlySet<string> = new Set(WRITES);

const CHANGES_AFTER_A_CUT_READ: ReadonlySet<string> = new Set([...WRITES, 'ensureEventSubscription', 'removeEventSubscription'] satisfies MethodName[]);

/** Whether a call of `method` that read a file the host ended early may have applied. */
export function cutReadMayHaveApplied(method: string): boolean {
  return CHANGES_AFTER_A_CUT_READ.has(method);
}

export function isWriteMethod(method: string): boolean {
  return WRITE_METHODS.has(method);
}

/** Whether a budget refusal of `method`, after the call sent `requests` requests, is a write that may have applied. */
export function budgetRefusalMayHaveApplied(method: string, requests: number): boolean {
  return requests > 0 && isWriteMethod(method);
}
