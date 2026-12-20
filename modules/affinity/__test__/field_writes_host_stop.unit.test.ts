// A record's custom fields are written one after another. The host ending the
// call after one was written must not read as "nothing was written".

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { writeFailureUnder, WRITE_MAY_HAVE_APPLIED_CODE } from 'engine-contracts';
import { isLimitReached, LIMIT_REACHED_CODE } from 'module-kit/retry_fetch';

import { AffinityAPIClient } from '../api_client';
import { AffinityOperations } from '../operations';
import { writeCustomFieldValues, type CheckedFieldValues } from '../shared';

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

const field = (id: number) => ({ id, name: `F${id}`, list_id: null, enrichment_source: null, value_type: 6, allows_multiple: false, dropdown_options: null });
const checked: CheckedFieldValues = {
  entityType: 'organization',
  values: [
    { key: 'F1', fieldDef: field(1), value: 'a' },
    { key: 'F2', fieldDef: field(2), value: 'b' },
  ],
};

/** The second field's write meets the host ending the call, or the first's does. */
function operationsStoppingAt(stoppedWrite: number): AffinityOperations {
  let writes = 0;
  const fetch: typeof globalThis.fetch = async (input, init) => {
    if (init?.method === 'POST') {
      if (++writes === stoppedWrite) throw Object.assign(new Error('limit'), { code: LIMIT_REACHED_CODE });
      return json({ id: 90 + writes, field_id: 1, entity_id: 3, value: 'x', list_entry_id: null });
    }
    return json([]);
  };
  const client = new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch, retry: { sleep: async () => undefined } });
  return new AffinityOperations(client);
}

describe('writing custom fields when the host ends the call', () => {
  it('after one field was written, the write as a whole may have been applied and the stop is its cause', async () => {
    const error: unknown = await writeCustomFieldValues(operationsStoppingAt(2), checked, { entityId: 3 }).catch((e: unknown) => e);
    expect(writeFailureUnder(error)?.code).toBe(WRITE_MAY_HAVE_APPLIED_CODE);
    expect(isLimitReached(error)).toBe(true);
  });

  it('with nothing sent yet, it stays a host stop and not a write outcome', async () => {
    const error: unknown = await writeCustomFieldValues(operationsStoppingAt(1), checked, { entityId: 3 }).catch((e: unknown) => e);
    expect(isLimitReached(error)).toBe(true);
    expect(writeFailureUnder(error)?.code).not.toBe(WRITE_MAY_HAVE_APPLIED_CODE);
  });
});
