// What a failed record write tells its host, for each way it can fail, as
// the module runs when built as a WebAssembly component: there its fetch
// gives a response with no body stream. Airtable has no header that makes a
// write safe to send again, so a write it may have taken is never sent again,
// and the run says so; a write it refused, or that never left, says it was not
// applied.

import { isHttp404 } from '@listen-fire/module-kit/adapter/not_found';
import { errorAnswer } from '@listen-fire/module-kit/adapter_protocol';
import { ComponentHeaders, ComponentResponse } from '@listen-fire/module-kit/component/web';
import { POLICY_REFUSAL_CODE } from '@listen-fire/module-kit/retry_fetch';

import { AirtableAPIClient } from '../api_client';

type Answer = { status: number; body: string } | { error: Error };

const connectionRefused = Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });
const connectionReset = Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('socket hang up'), { code: 'ECONNRESET' }) });
const policyRefusal = Object.assign(new Error('the host may not reach api.airtable.com'), { code: POLICY_REFUSAL_CODE });

/** A component's fetch, answering each request with `answer` and counting what was sent. */
function airtable(answer: (n: number) => Answer) {
  let sent = 0;
  const componentFetch = async (input: URL): Promise<ComponentResponse> => {
    sent += 1;
    const next = answer(sent);
    if ('error' in next) throw next.error;
    return new ComponentResponse(input.href, next.status, new ComponentHeaders([['content-type', 'application/json']]), new TextEncoder().encode(next.body));
  };
  // The component installs its fetch on the global by Reflect too: its response is the subset of Response it builds.
  const fetchImpl: typeof fetch = (...args) => Reflect.apply(componentFetch, undefined, args);
  const client = new AirtableAPIClient({
    baseUrl: 'https://api.airtable.com',
    tokens: { accessToken: async () => 'token', refresh: async () => undefined },
    fetch: fetchImpl,
    retry: { sleep: async () => undefined, random: () => 1 },
  });
  return { client, sent: () => sent };
}

const writes = {
  create: (client: AirtableAPIClient) => client.createRecord({ baseId: 'app1', tableId: 'tbl1', fields: { Name: 'x' } }),
  update: (client: AirtableAPIClient) => client.updateRecord({ baseId: 'app1', tableId: 'tbl1', recordId: 'rec1', fields: { Name: 'x' } }),
  delete: (client: AirtableAPIClient) => client.deleteRecord({ baseId: 'app1', tableId: 'tbl1', recordId: 'rec1' }),
};

const code = (error: unknown) => errorAnswer('createRecord', error);
const NOT_APPLIED = { ok: false, error: { code: 'write_not_applied', retryable: false } };
const MAY_HAVE_APPLIED = { ok: false, error: { code: 'write_may_have_applied', retryable: false } };

describe.each(Object.entries(writes))('a record %s that fails', (_kind, write) => {
  it('with a server error is not sent again, and may have been applied', async () => {
    const vendor = airtable(() => ({ status: 500, body: '{"error":"SERVER_ERROR"}' }));
    const error = await write(vendor.client).catch((e: unknown) => e);
    expect(code(error)).toMatchObject(MAY_HAVE_APPLIED);
    expect(error).toMatchObject({ message: expect.stringMatching(/HTTP 500: {"error":"SERVER_ERROR"}; the write may have been applied/) });
    expect(vendor.sent()).toBe(1);
  });

  it('with a server error every time is not sent again, and may have been applied', async () => {
    const vendor = airtable(() => ({ status: 503, body: '{"error":"SERVICE_UNAVAILABLE"}' }));
    expect(code(await write(vendor.client).catch((e: unknown) => e))).toMatchObject(MAY_HAVE_APPLIED);
    expect(vendor.sent()).toBe(1);
  });

  it('with its answer lost is not sent again, and may have been applied', async () => {
    const vendor = airtable(() => ({ error: connectionReset }));
    expect(code(await write(vendor.client).catch((e: unknown) => e))).toMatchObject(MAY_HAVE_APPLIED);
    expect(vendor.sent()).toBe(1);
  });

  it('with an answer that cannot be read after Airtable took it may have been applied', async () => {
    const vendor = airtable(() => ({ status: 200, body: '<html>not json</html>' }));
    expect(code(await write(vendor.client).catch((e: unknown) => e))).toMatchObject(MAY_HAVE_APPLIED);
    expect(vendor.sent()).toBe(1);
  });

  it('because Airtable refused it (422) was not applied, and says what Airtable said', async () => {
    const vendor = airtable(() => ({ status: 422, body: '{"error":{"type":"INVALID_VALUE_FOR_COLUMN"}}' }));
    const error = await write(vendor.client).catch((e: unknown) => e);
    expect(code(error)).toMatchObject(NOT_APPLIED);
    expect(error).toMatchObject({ message: expect.stringMatching(/HTTP 422 .*INVALID_VALUE_FOR_COLUMN/) });
    expect(vendor.sent()).toBe(1);
  });

  it('because the connection was never made, until the retries are spent, was not applied', async () => {
    const vendor = airtable(() => ({ error: connectionRefused }));
    expect(code(await write(vendor.client).catch((e: unknown) => e))).toMatchObject(NOT_APPLIED);
    expect(vendor.sent()).toBe(5);
  });

  it('because the host refused to send it was not applied, and says why', async () => {
    const vendor = airtable(() => ({ error: policyRefusal }));
    const error = await write(vendor.client).catch((e: unknown) => e);
    expect(code(error)).toMatchObject(NOT_APPLIED);
    expect(error).toMatchObject({ message: expect.stringMatching(/the host may not reach api\.airtable\.com/) });
    expect(vendor.sent()).toBe(1);
  });
});

describe.each(Object.entries(writes))('a record %s that Airtable answers', (_kind, write) => {
  it('with 403 was not applied', async () => {
    const vendor = airtable(() => ({ status: 403, body: '{"error":{"type":"INVALID_PERMISSIONS"}}' }));
    const error = await write(vendor.client).catch((e: unknown) => e);
    expect(code(error)).toMatchObject(NOT_APPLIED);
    expect(error).toMatchObject({ message: expect.stringMatching(/HTTP 403 .*INVALID_PERMISSIONS/) });
    expect(vendor.sent()).toBe(1);
  });

  it('with "slow down" every time was not applied, once the retries are spent', async () => {
    const vendor = airtable(() => ({ status: 429, body: '{"error":{"type":"RATE_LIMIT_REACHED"}}' }));
    expect(code(await write(vendor.client).catch((e: unknown) => e))).toMatchObject(NOT_APPLIED);
    expect(vendor.sent()).toBe(2);
  });

  it('with "slow down" and then a server error may have been applied, and is not sent again after the server error', async () => {
    const vendor = airtable((n) => (n === 1 ? { status: 429, body: '{}' } : { status: 500, body: '{"error":"SERVER_ERROR"}' }));
    expect(code(await write(vendor.client).catch((e: unknown) => e))).toMatchObject(MAY_HAVE_APPLIED);
    expect(vendor.sent()).toBe(2);
  });

  it('with success but an answer of the wrong shape may have been applied, since Airtable took it', async () => {
    const vendor = airtable(() => ({ status: 200, body: '{"unexpected":true}' }));
    expect(code(await write(vendor.client).catch((e: unknown) => e))).toMatchObject(MAY_HAVE_APPLIED);
    expect(vendor.sent()).toBe(1);
  });
});

describe('a record that is gone', () => {
  it('still reads as not found when an update is answered 404', async () => {
    const vendor = airtable(() => ({ status: 404, body: '{"error":"NOT_FOUND"}' }));
    const error = await writes.update(vendor.client).catch((e: unknown) => e);
    expect(isHttp404(error)).toBe(true);
    expect(code(error)).toMatchObject(NOT_APPLIED);
  });

  it('was not applied when a delete is answered 404', async () => {
    const vendor = airtable(() => ({ status: 404, body: '{"error":"NOT_FOUND"}' }));
    const error = await writes.delete(vendor.client).catch((e: unknown) => e);
    expect(code(error)).toMatchObject(NOT_APPLIED);
    expect(vendor.sent()).toBe(1);
  });
});
