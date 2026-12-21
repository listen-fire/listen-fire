// What a failed write to Google is reported as, decided in one place from one
// fact kept per write: whether any request of it may have changed something
// at Google. Never sent, or refused by a 4xx other than 408: not applied.
// Anything else, or any failure after an earlier request may have changed
// something: may have applied, naming what it may have made.

import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { GoogleApiError } from '../google_fetch';
import { WriteCall, writeFailure, writing } from '../write_call';

const naming = { subject: "Google Drive: creating the folder 'Deals'", change: 'made the folder', look: 'Look in the folder before running again.' };

function call(): WriteCall {
  const made = new WriteCall();
  made.named(naming);
  return made;
}

const answered = (status: number): typeof fetch => async () => new Response(status === 308 ? null : '{}', { status });
const throwing = (error: unknown): typeof fetch => async () => {
  throw error;
};

describe('the one fact a write keeps', () => {
  it.each([
    ['a 2xx', answered(200)],
    ['a 308', answered(308)],
    ['a 408', answered(408)],
    ['a 501', answered(501)],
  ])('moves to "may have changed something" on %s', async (_what, send) => {
    const write = call();
    await write.watching(send)('https://drive.test/x', { method: 'POST' });
    expect(write.mayHaveChanged).toBe(true);
  });

  it.each([
    ['a cut connection', new TypeError('fetch failed')],
    ["the kit's may have applied", new WriteMayHaveAppliedError('POST /x: HTTP 503; the write may have been applied')],
  ])('moves on %s', async (_what, error) => {
    const write = call();
    await expect(write.watching(throwing(error))('https://drive.test/x', { method: 'POST' })).rejects.toBe(error);
    expect(write.mayHaveChanged).toBe(true);
  });

  it.each([
    ['a 400', answered(400)],
    ['a 403', answered(403)],
    ['a 404', answered(404)],
    ['a token refused', throwing(new CredentialRefusedError('refused'))],
    ["the kit's not applied", throwing(new WriteNotAppliedError('POST /x: HTTP 429 after 4 attempts; the write was not applied'))],
    ['a host refusal by policy', throwing(Object.assign(new Error('not a public address'), { code: 'LF_POLICY_REFUSAL' }))],
  ])('stays at "nothing changed" on %s', async (_what, send) => {
    const write = call();
    await write.watching(send)('https://drive.test/x', { method: 'POST' }).catch(() => undefined);
    expect(write.mayHaveChanged).toBe(false);
  });

  it('never moves back', async () => {
    const write = call();
    await write.watching(answered(200))('https://drive.test/x', { method: 'POST' });
    await write.watching(answered(404))('https://drive.test/x', { method: 'POST' });
    expect(write.mayHaveChanged).toBe(true);
  });

  it('is not moved by a read', async () => {
    const write = call();
    await write.watching(answered(500))('https://drive.test/x', { method: 'GET' });
    expect(write.mayHaveChanged).toBe(false);
  });
});

describe('the one classifier', () => {
  it('reports a 4xx refusal as not applied while nothing may have changed, in its own words', () => {
    const failure = writeFailure(new GoogleApiError('Google Drive: creating a folder failed: HTTP 403: no', 403, { said: 'HTTP 403: no' }), call());
    expect(failure).toBeInstanceOf(WriteNotAppliedError);
    expect(failure).toMatchObject({ message: 'Google Drive: creating a folder failed: HTTP 403: no', status: 403 });
  });

  it('reports a check that failed before any request as not applied', () => {
    expect(writeFailure(new Error('no parent folder'), call())).toBeInstanceOf(WriteNotAppliedError);
  });

  it('passes on a token Google refused while nothing may have changed, for the host to sign in again', () => {
    const refused = new CredentialRefusedError('refused');
    expect(writeFailure(refused, call())).toBe(refused);
  });

  it('reports any failure after something may have changed as may have applied, naming what, before reading its type', async () => {
    const write = call();
    await write.watching(answered(503))('https://drive.test/x', { method: 'POST' });
    for (const error of [
      new GoogleApiError('Google Drive: x failed: HTTP 403: no', 403, { said: 'HTTP 403, forbidden: no' }),
      new CredentialRefusedError('Google refused the access token (HTTP 401): sign in again.'),
      new WriteNotAppliedError('refused by the host'),
      new Error('not JSON'),
    ]) {
      const failure = writeFailure(error, write);
      expect(failure).toBeInstanceOf(WriteMayHaveAppliedError);
      expect(failure.message).toMatch(/^Google Drive: creating the folder 'Deals' may have made the folder: .+\. Look in the folder before running again\.$/);
    }
    expect(writeFailure(new GoogleApiError('x', 403, { said: 'HTTP 403, forbidden: no' }), write).message).toBe(
      "Google Drive: creating the folder 'Deals' may have made the folder: Google answered HTTP 403, forbidden: no. Look in the folder before running again.",
    );
  });

  it("names what the write is known to have made", async () => {
    const write = call();
    await write.watching(answered(200))('https://drive.test/x', { method: 'POST' });
    write.exists('the folder f-1');
    expect(writeFailure(new Error('the grant could not be kept.'), write).message).toBe(
      "Google Drive: creating the folder 'Deals' made the folder f-1, but the grant could not be kept. Look in the folder before running again.",
    );
  });

  it("rewords the kit's may have applied to name what it may have made", () => {
    const failure = writeFailure(new WriteMayHaveAppliedError('POST /drive/v3/files: HTTP 503; the write may have been applied, so it was not sent again'), call());
    expect(failure).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(failure.message).toMatch(/^Google Drive: creating the folder 'Deals' may have made the folder: POST/);
  });

  it('passes on a failure the write already worded, as it is', () => {
    const write = call();
    const worded = write.mayHaveApplied('Google could not be asked');
    expect(writeFailure(worded, write)).toBe(worded);
    expect(worded.message).toBe("Google Drive: creating the folder 'Deals' may have made the folder: Google could not be asked. Look in the folder before running again.");
  });

  it('wraps a write so its failure comes out classified', async () => {
    await expect(writing(call(), async () => Promise.reject(new Error('no parent')))).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(writing(call(), async () => 'made')).resolves.toBe('made');
  });
});
