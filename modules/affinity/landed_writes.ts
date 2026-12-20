// What one write had already done in Affinity when it failed. A write is
// several requests (the record, its fields, its links, the read back); once one
// that changes data has been answered as done, the record is changed, so any
// failure after it leaves the write half done, whatever the failure was: a
// refusal, the module's own rate gate, the host refusing or stopping a
// request, a refused key, a time out. Running it again blind could apply the
// half that landed twice, so it fails as "may have been applied" and says what
// landed. Before any request that changes data was sent, nothing changed.

import { writeFailureUnder, WRITE_MAY_HAVE_APPLIED_CODE } from 'engine-contracts';
import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
import { endedByHost, isLimitReached } from 'module-kit/retry_fetch';

/** The data-changing requests of one write: how many were sent, and which
 *  Affinity answered as done, in order. */
export class WriteLedger {
  sent = 0;
  readonly landed: { request: string; id?: number }[] = [];

  /** The line a failure carries for a request that landed. */
  private static said({ request, id }: { request: string; id?: number }): string {
    return id === undefined ? request : `${request} (answered with id ${id})`;
  }

  /** The failure this write ends with, given what it had done. */
  failure(err: unknown): unknown {
    const message = err instanceof Error ? err.message : String(err);
    if (this.landed.length > 0) {
      const failedStep =
        writeFailureUnder(err)?.code === WRITE_MAY_HAVE_APPLIED_CODE
          ? 'The step that failed may have been done too; the steps after it were not.'
          : 'The step that failed, and the steps after it, were not done.';
      return new WriteMayHaveAppliedError(
        `${message} Before this failure Affinity had already done: ${this.landed.map(WriteLedger.said).join('; ')}. ${failedStep} ` +
          'Look at those records in Affinity before running the write again.',
        { cause: err, ...(statusOf(err) !== undefined ? { status: statusOf(err) } : {}) },
      );
    }
    // A host stop or a refused key keeps its own kind: the host reads it.
    const endsTheCall = isLimitReached(err) || endedByHost(err) || err instanceof CredentialRefusedError;
    if (this.sent === 0 && writeFailureUnder(err) === undefined && !endsTheCall) {
      return new WriteNotAppliedError(message, { cause: err });
    }
    return err;
  }
}

function statusOf(err: unknown): number | undefined {
  const status: unknown = typeof err === 'object' && err !== null ? Reflect.get(err, 'status') : undefined;
  return typeof status === 'number' ? status : undefined;
}
