// A location field takes the record Affinity takes: street_address, city,
// state, country and continent, each optional. The module passes the record
// through and asks no model to read an address out of text: a text value is
// refused, naming the five keys.

import type { AffinityOperations } from '../operations';

import { resolveFieldValue } from '../shared';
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
