// A location field takes the record Affinity takes: street_address, city,
// state, country and continent, each optional. The module passes the record
// through and asks no model to read an address out of text: a text value is
// refused, naming the five keys.

import type { AffinityOperations } from '../operations';

import { checkCustomFieldValues, resolveFieldValue } from '../shared';
import { valueType } from '../api_client';

const LOCATION = { value_type: valueType.LOCATION };
// A location value names no other record, so nothing here reaches the operations.
const operations = {} as AffinityOperations;

describe('a location field takes a record', () => {
  it('passes a record through, its missing keys as null', async () => {
    expect(await resolveFieldValue(operations, LOCATION, { city: 'London', country: 'United Kingdom' })).toEqual({
      street_address: null,
      city: 'London',
      state: null,
      country: 'United Kingdom',
      continent: null,
    });
  });

  it('refuses text, naming the five keys', async () => {
    await expect(resolveFieldValue(operations, LOCATION, 'London, UK')).rejects.toThrow(
      'a location field takes a record with any of street_address, city, state, country and continent, each text or null',
    );
  });

  it('refuses a record with a key Affinity does not take', async () => {
    await expect(resolveFieldValue(operations, LOCATION, { town: 'London' })).rejects.toThrow('street_address, city, state, country and continent');
  });
});

// The value is checked before the record is created or changed: the check
// reads the workspace's fields and nothing else.
describe('a location given as text is refused before anything is written', () => {
  const HQ = { id: 318, name: 'HQ', list_id: null, enrichment_source: 'none', value_type: valueType.LOCATION, allows_multiple: false, dropdown_options: [] };
  const client = { getFields: jest.fn(async () => [HQ]) };
  const reading = { getClient: () => client } as unknown as AffinityOperations;

  it('refuses text, naming the five keys', async () => {
    await expect(
      checkCustomFieldValues(reading, { entityType: 'organization', fieldValues: { HQ: 'London, UK' } }),
    ).rejects.toThrow('a location field takes a record with any of street_address, city, state, country and continent');
  });

  it('passes a record', async () => {
    const checked = await checkCustomFieldValues(reading, { entityType: 'organization', fieldValues: { HQ: { city: 'London' } } });
    expect(checked.values.map((v) => [v.fieldDef.id, v.value])).toEqual([[318, { city: 'London' }]]);
  });
});
