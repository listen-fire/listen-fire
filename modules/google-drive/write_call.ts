// What a failed write to Google is reported as. A person deciding whether to
// run again needs one of two answers: nothing changed at Google (running again
// does it once), or something may have (running again may do it twice, and a
// duplicate made silently is as bad as a loss). Every write of the module,
// Drive's and Sheets' alike, keeps one fact while it runs, whether any of its
// requests may have changed something at Google, and one function reads that
// fact first, before the type of the failure: once something may have changed,
// no later refusal, token refused or host refusal can make the write "not
// applied", since an earlier request of it may already have made the file.

import type { StreamingFetch } from 'module-kit/request_body';

import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { isPolicyRefusal } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { GoogleApiError } from './google_fetch';

/** How a write's failure names it. */
export interface WriteNaming {
  /** `Google Drive: creating the folder 'Deals'`. */
  subject: string;
  /** What it may have done: `made the folder`. */
  change: string;
  /** Where to look before running again, as a sentence. */
  look: string;
}

/** A status by which Google says it did not process the request: a 4xx other
 *  than 408, which is only a clock that ran out while the request was arriving. */
export function turnedAway(status: number): boolean {
  return status >= 400 && status < 500 && status !== 408;
}

/** Whether a request that failed with `error` may have changed something: only
 *  a refusal of a request that changed nothing says it did not. The kit's
 *  retries sit under the watch, so its own verdict on a write it gave up on is
 *  read here. */
function failureChangedNothing(error: unknown): boolean {
  return error instanceof WriteNotAppliedError || error instanceof CredentialRefusedError || isPolicyRefusal(error);
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** What happened, said inside a sentence of the write's own. */
function reasonOf(error: unknown): string {
  if (error instanceof GoogleApiError) return `Google answered ${error.said}`;
  return messageOf(error).replace(/\.\s*$/, '');
}

function statusOf(error: unknown): number | undefined {
  const status: unknown = typeof error === 'object' && error !== null ? Reflect.get(error, 'status') : undefined;
  return typeof status === 'number' ? status : undefined;
}

/** One write, as it runs: what it is, and how far its requests got. */
export class WriteCall {
  private changed = false;
  private naming: WriteNaming = { subject: 'Google Drive: the write', change: 'changed something', look: 'Look in Google Drive before running again.' };
  private made: string | undefined;
  private readonly worded = new WeakSet<object>();

  /** Whether any request of this write may have changed something at Google. It only moves forward. */
  get mayHaveChanged(): boolean {
    return this.changed;
  }

  named(naming: WriteNaming): void {
    this.naming = naming;
  }

  /** Something the write is known to have made, for its failure to name: `the spreadsheet abc`. */
  exists(what: string): void {
    this.made = what;
  }

  /** A failure of this write, worded by it, that may have applied: passed on as it is. */
  mayHaveApplied(reason: string, cause?: unknown): WriteMayHaveAppliedError {
    const { subject, change, look } = this.naming;
    const said = this.made === undefined ? `${subject} may have ${change}: ${reason}. ${look}` : `${subject} made ${this.made}, but ${reason}. ${look}`;
    const status = statusOf(cause);
    const failure = new WriteMayHaveAppliedError(said, { ...(cause === undefined ? {} : { cause }), ...(status === undefined ? {} : { status }) });
    this.worded.add(failure);
    return failure;
  }

  /** Whether this write worded `error` itself. */
  wordedIt(error: unknown): error is WriteMayHaveAppliedError {
    return typeof error === 'object' && error !== null && this.worded.has(error);
  }

  /** A change the write makes outside Google (its kept state): once it is
   *  started, a failure of it may have changed something. */
  async changing<T>(work: () => Promise<T>): Promise<T> {
    try {
      return await work();
    } catch (error) {
      this.changed = true;
      throw error;
    }
  }

  /** A Google fetch (the kit's retries under it) whose requests that may change
   *  something tell this write what each answer showed; a read changes nothing
   *  and is passed through. */
  watching<F extends StreamingFetch>(send: F): F;
  watching(send: StreamingFetch): StreamingFetch {
    return async (input, init) => {
      const method = (init?.method ?? 'GET').toUpperCase();
      if (method === 'GET' || method === 'HEAD') return send(input, init);
      try {
        const response = await send(input, init);
        if (!turnedAway(response.status)) this.changed = true;
        return response;
      } catch (error) {
        if (!failureChangedNothing(error)) this.changed = true;
        throw error;
      }
    };
  }
}

/** The one classifier: what a failed write is reported as. */
export function writeFailure(error: unknown, call: WriteCall): Error {
  if (call.wordedIt(error)) return error;
  if (call.mayHaveChanged || error instanceof WriteMayHaveAppliedError) return call.mayHaveApplied(reasonOf(error), error);
  if (error instanceof WriteNotAppliedError || error instanceof CredentialRefusedError) return error;
  const status = statusOf(error);
  return new WriteNotAppliedError(messageOf(error), { cause: error, ...(status === undefined ? {} : { status }) });
}

/** Runs a write, its failure reported through the one classifier. */
export async function writing<T>(call: WriteCall, work: () => Promise<T>): Promise<T> {
  try {
    return await work();
  } catch (error) {
    throw writeFailure(error, call);
  }
}
