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
import { describeTableAt } from '../schema_catalog';

type Answer = { status: number; body: string } | { error: Error };

const connectionRefused = Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });
const connectionReset = Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('socket hang up'), { code: 'ECONNRESET' }) });
const policyRefusal = Object.assign(new Error('the host may not reach api.airtable.com'), { code: POLICY_REFUSAL_CODE });

/** A component's fetch, answering each request with `answer` and counting what was sent. */
function airtable(answer: (n: number, url: URL) => Answer) {
  let sent = 0;
  const componentFetch = async (input: URL): Promise<ComponentResponse> => {
    sent += 1;
    const next = answer(sent, input);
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

const UNKNOWN_OPTION_BODY = '{"error":{"type":"INVALID_MULTIPLE_CHOICE_OPTIONS","message":"Insufficient permissions to create new select option \\"\\"Lost\\"\\""}}';
const TABLES = {
  tables: [
    {
      id: 'tbl1',
      name: 'Companies',
      primaryFieldId: 'fldName',
      fields: [
        { id: 'fldName', name: 'Name', type: 'singleLineText' },
        { id: 'fldStage', name: 'Stage', type: 'singleSelect', options: { choices: [{ id: 'selOpen', name: 'Open' }, { id: 'selWon', name: 'Won' }] } },
        { id: 'fldTags', name: 'Tags', type: 'multipleSelects', options: { choices: [{ id: 'selHot', name: 'Hot' }] } },
      ],
    },
  ],
};

/** Airtable with `TABLES`, refusing every record write with `refusal`. */
function airtableRefusing(refusal: string) {
  return airtable((_n, url) => (url.pathname.startsWith('/v0/meta/') ? { status: 200, body: JSON.stringify(TABLES) } : { status: 422, body: refusal }));
}

const recordWrites = {
  create: (client: AirtableAPIClient, fields: Record<string, unknown>) => client.createRecord({ baseId: 'app1', tableId: 'tbl1', fields }),
  update: (client: AirtableAPIClient, fields: Record<string, unknown>) => client.updateRecord({ baseId: 'app1', tableId: 'tbl1', recordId: 'rec1', fields }),
};

describe.each(Object.entries(recordWrites))('a record %s with a select value that is no choice', (_kind, write) => {
  it('a 422 for an unknown select option is refused as UnknownOption naming the field and option', async () => {
    const vendor = airtableRefusing(UNKNOWN_OPTION_BODY);
    // Written by field id, as the module writes; the first select field with an unknown value is named, by its name.
    const error = await write(vendor.client, { fldName: 'Acme', fldStage: 'Lost' }).catch((e: unknown) => e);
    expect(code(error)).toMatchObject({ ok: false, error: { code: 'write_not_applied', retryable: false, refusal: { kind: 'UnknownOption', fields: { Field: 'Stage', Option: 'Lost' } } } });
    expect(error).toMatchObject({ message: 'Insufficient permissions to create new select option ""Lost""' });
  });

  it('names the option of a multiple select that is no choice, not one that is', async () => {
    const vendor = airtableRefusing(UNKNOWN_OPTION_BODY);
    const error = await write(vendor.client, { Tags: ['Hot', 'Cold'] }).catch((e: unknown) => e);
    expect(code(error)).toMatchObject({ error: { refusal: { kind: 'UnknownOption', fields: { Field: 'Tags', Option: 'Cold' } } } });
  });

  it('a 422 for an unknown select option the module cannot place is not applied, with no kind', async () => {
    // Every written select value is a choice, so the schema does not say which one Airtable meant.
    const vendor = airtableRefusing(UNKNOWN_OPTION_BODY);
    const error = await write(vendor.client, { fldName: 'Acme', fldStage: 'Won' }).catch((e: unknown) => e);
    const answer = code(error) as { error: Record<string, unknown> };
    expect(answer).toMatchObject(NOT_APPLIED);
    expect(answer.error.refusal).toBeUndefined();
    expect(error).toMatchObject({ message: expect.stringMatching(/HTTP 422 .*INVALID_MULTIPLE_CHOICE_OPTIONS/) });
  });

  it('is not applied, with no kind, when the table cannot be read', async () => {
    const vendor = airtable((_n, url) => (url.pathname.startsWith('/v0/meta/') ? { status: 500, body: '{}' } : { status: 422, body: UNKNOWN_OPTION_BODY }));
    const answer = code(await write(vendor.client, { fldStage: 'Lost' }).catch((e: unknown) => e)) as { error: Record<string, unknown> };
    expect(answer).toMatchObject(NOT_APPLIED);
    expect(answer.error.refusal).toBeUndefined();
  });

  it('is not refused as UnknownOption for any other 422', async () => {
    const vendor = airtableRefusing('{"error":{"type":"INVALID_VALUE_FOR_COLUMN"}}');
    const answer = code(await write(vendor.client, { fldStage: 'Lost' }).catch((e: unknown) => e)) as { error: Record<string, unknown> };
    expect(answer.error.refusal).toBeUndefined();
  });
});

describe('every table type', () => {
  it('every table type declares UnknownOption', async () => {
    const vendor = airtable((_n, url) => (url.pathname === '/v0/meta/bases' ? { status: 200, body: '{"bases":[{"id":"app1","name":"Pipeline"}]}' } : { status: 200, body: JSON.stringify(TABLES) }));
    const descriptor = await describeTableAt({ client: vendor.client, teamId: 'team-refusals', baseId: 'app1', tableId: 'tbl1', positioned: false });
    expect(descriptor?.refusals).toEqual([
      { kind: 'UnknownOption', description: 'The select field has no such option.', fields: { Field: { kind: 'string' }, Option: { kind: 'string' } } },
    ]);
  });
});
