// A field value Affinity cannot take fails the write by name, before anything
// is sent: an option the dropdown does not have (after reading the catalog
// again once, for an option added since it was read), text that is not a
// number or a date, a list's field on a write that is not on the list. A
// value written as nothing clears the field.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { writeFailureUnder, WRITE_MAY_HAVE_APPLIED_CODE, WRITE_NOT_APPLIED_CODE } from 'engine-contracts';

import { affinityAdapterPerCall, type AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { FakeAffinity } from './deal_sync_fixture';
import { globalFetch } from './global_fetch';

let tenants = 0;
function adapterOn(fake: FakeAffinity): AffinityAdapter {
  fake.install();
  tenants += 1;
  const apiKey = `values-${tenants}`;
  const shape = new Map();
  return affinityAdapterPerCall({
    tenant: `team-values-${tenants}`,
    client: async () => new AffinityAPIClient({ apiKey, baseUrl: 'https://affinity.test', fetch: globalFetch, shape }),
    files: {
      read: () => {
        throw new Error('no files here');
      },
    },
  });
}

const MUTATION = {} as never;
const STAGE = 350;
const FOUNDED = 352;

const createAcme = (adapter: AffinityAdapter, fields: Record<string, unknown>) =>
  adapter.createRecord({ recordType: 'Organization', fields: { Name: 'Acme', ...fields }, parentLinks: [], mutationContext: MUTATION }).then(
    () => undefined,
    (e: unknown) => e,
  );

const updateOf = (adapter: AffinityAdapter, id: number, fields: Record<string, unknown>) =>
  adapter.updateRecord({ recordType: 'Organization', externalId: String(id), fields, parentLinks: [], mutationContext: MUTATION });

const sent = (fake: FakeAffinity) => fake.requests.filter((r) => !r.startsWith('GET '));

describe('a value the field cannot take', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it.each([
    ['an option the dropdown does not have', { Stage: 'Lost' }, 'AffinityAdapter: the field "Stage" takes one of its options ("Lead", "Won"); the write gave the text "Lost". Nothing was written.'],
    ['text that is not a number', { Headcount: 'about forty' }, 'AffinityAdapter: the field "Headcount" takes a number; the write gave the text "about forty". Nothing was written.'],
    ['a truth value where a number goes', { Headcount: true }, 'AffinityAdapter: the field "Headcount" takes a number; the write gave the truth value true. Nothing was written.'],
    ['text that is not a date', { Founded: 'last spring' }, 'AffinityAdapter: the field "Founded" takes a date; the write gave the text "last spring". Nothing was written.'],
  ])('%s fails the write by name, as not applied, and nothing is sent', async (_case, fields, message) => {
    const fake = new FakeAffinity({ valueFields: true });
    const failure = await createAcme(adapterOn(fake), fields);
    expect(failure).toMatchObject({ message });
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(sent(fake)).toEqual([]);
  });

  it.each([
    ['a record', { city: 'Paris' }, 'the record {"city":"Paris"}'],
    ['a list', ['a', 'b'], 'the list ["a","b"]'],
  ])('%s written to a text field fails the write by name, as not applied, and nothing is sent', async (_case, value, written) => {
    const fake = new FakeAffinity();
    const failure = await adapterOn(fake)
      .createRecord({ recordType: 'Person', fields: { 'First name': 'Ada', 'LinkedIn URL': value }, parentLinks: [], mutationContext: MUTATION })
      .then(
        () => undefined,
        (e: unknown) => e,
      );
    expect(failure).toMatchObject({ message: `AffinityAdapter: the field "LinkedIn URL" takes text, a number or a truth value; the write gave ${written}. Nothing was written.` });
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(sent(fake)).toEqual([]);
  });

  it.each([['text', 'https://l.test/ada', 'https://l.test/ada'], ['a number', 7, '7'], ['a truth value', true, 'true']])('%s is written to a text field', async (_case, value, sentAs) => {
    const fake = new FakeAffinity();
    const failure = await adapterOn(fake)
      .createRecord({ recordType: 'Person', fields: { 'First name': 'Ada', 'LinkedIn URL': value }, parentLinks: [], mutationContext: MUTATION })
      .then(
        () => undefined,
        (e: unknown) => e,
      );
    expect(failure).toBeUndefined();
    expect([...fake.values.values()].map((row) => row.value)).toEqual([sentAs]);
  });

  it('a list\'s field on the company itself fails by name, and nothing is sent', async () => {
    const fake = new FakeAffinity();
    const failure = await createAcme(adapterOn(fake), { '[Master Deals List] Status': 'Current Dealflow' });
    expect(failure).toMatchObject({ message: expect.stringContaining('the field "[Master Deals List] Status" belongs to an Affinity list') });
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(sent(fake)).toEqual([]);
  });

  it('numbers and dates that read as such are written', async () => {
    const fake = new FakeAffinity({ valueFields: true });
    const failure = await createAcme(adapterOn(fake), { Headcount: '42', Founded: '2019-03-01', Stage: 'Won' });
    expect(failure).toBeUndefined();
    expect([...fake.values.values()].map((row) => row.value).sort()).toEqual([42, STAGE * 100 + 1, '2019-03-01T00:00:00.000Z'].sort());
  });
});

describe('an option added in Affinity since the catalog was read (T9)', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it('is found by reading the catalog again once, and written', async () => {
    const fake = new FakeAffinity({ valueFields: true });
    const adapter = adapterOn(fake);
    const acme = fake.org({ name: 'Acme' });
    await updateOf(adapter, acme.id, { Stage: 'Lead' });
    const catalogReads = () => fake.requests.filter((r) => r.startsWith('GET /fields')).length;
    const before = catalogReads();

    fake.addOption(STAGE, 'Lost');
    await updateOf(adapter, acme.id, { Stage: 'Lost' });

    expect(catalogReads()).toBe(before + 1);
    expect([...fake.values.values()].find((row) => row.field_id === STAGE)?.value).toBe(STAGE * 100 + 2);
  });

  it('an option still unknown after the second read fails, and the catalog is read again only once', async () => {
    const fake = new FakeAffinity({ valueFields: true });
    const adapter = adapterOn(fake);
    const acme = fake.org({ name: 'Acme' });
    await updateOf(adapter, acme.id, { Stage: 'Lead' });
    const catalogReads = () => fake.requests.filter((r) => r.startsWith('GET /fields')).length;
    const before = catalogReads();
    const writes = sent(fake).length;

    await expect(updateOf(adapter, acme.id, { Stage: 'Gone' })).rejects.toThrow('the field "Stage" takes one of its options ("Lead", "Won"); the write gave the text "Gone"');
    expect(catalogReads()).toBe(before + 1);
    expect(sent(fake)).toHaveLength(writes);
  });
});

describe('a value written as nothing clears the field', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it.each([null, ''])('%j deletes the value the field holds', async (cleared) => {
    const fake = new FakeAffinity({ valueFields: true });
    const acme = fake.org({ name: 'Acme' });
    const row = fake.value({ fieldId: FOUNDED, entityId: acme.id, entityType: 1, value: '2019-03-01T00:00:00.000Z' });
    await updateOf(adapterOn(fake), acme.id, { Founded: cleared });
    expect(sent(fake)).toEqual([`DELETE /field-values/${row.id}`]);
    expect(fake.values.has(row.id)).toBe(false);
  });

  it('a field that holds nothing is left as it is, and nothing is sent', async () => {
    const fake = new FakeAffinity({ valueFields: true });
    const acme = fake.org({ name: 'Acme' });
    await updateOf(adapterOn(fake), acme.id, { Founded: null });
    expect(sent(fake)).toEqual([]);
  });
});

describe('a record or a list written to a field that names a person or a company', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it.each([
    ['a record', { city: 'Paris' }, 'the record {"city":"Paris"}'],
    ['a list', ['Ada'], 'the list ["Ada"]'],
  ])('%s fails the write by name, as not applied, and neither searches for nor creates a person', async (_case, value, written) => {
    const fake = new FakeAffinity();
    const acme = fake.org({ name: 'Acme' });
    const failure = await updateOf(adapterOn(fake), acme.id, { Founders: value }).then(
      () => undefined,
      (e: unknown) => e,
    );
    expect(failure).toMatchObject({
      message: `AffinityAdapter: the field "Founders" takes the name of a person, as text; the write gave ${written}. Nothing was written.`,
    });
    expect(writeFailureUnder(failure)?.code).toBe(WRITE_NOT_APPLIED_CODE);
    expect(sent(fake)).toEqual([]);
    expect(fake.requests.filter((r) => r.startsWith('GET /persons'))).toEqual([]);
  });
});

describe('a clear of a field holding several values that fails on the second delete', () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  it('is a write that may have been applied, and its text names the value that was removed', async () => {
    const fake = new FakeAffinity({ valueFields: true });
    const acme = fake.org({ name: 'Acme' });
    const first = fake.value({ fieldId: FOUNDED, entityId: acme.id, entityType: 1, value: '2019-03-01T00:00:00.000Z' });
    const second = fake.value({ fieldId: FOUNDED, entityId: acme.id, entityType: 1, value: '2020-03-01T00:00:00.000Z' });
    const adapter = adapterOn(fake);
    const real = global.fetch;
    global.fetch = (async (input: URL | string, init?: RequestInit) =>
      init?.method === 'DELETE' && new URL(String(input)).pathname === `/field-values/${second.id}`
        ? new Response('{"message":"unavailable"}', { status: 500 })
        : real(input, init)) as typeof fetch;

    const failure = await updateOf(adapter, acme.id, { Founded: null }).then(
      () => undefined,
      (e: unknown) => e,
    );

    expect(writeFailureUnder(failure)?.code).toBe(WRITE_MAY_HAVE_APPLIED_CODE);
    expect(failure).toMatchObject({ message: expect.stringContaining(`DELETE /field-values/${first.id}`) });
    expect(fake.values.has(first.id)).toBe(false);
    expect(fake.values.has(second.id)).toBe(true);
  });
});

describe("a list entry's own field written as nothing clears it", () => {
  const realFetch = global.fetch;
  afterEach(() => {
    global.fetch = realFetch;
  });

  const STATUS = 310;

  it.each([null, ''])('%j deletes the value the entry holds', async (cleared) => {
    const fake = new FakeAffinity({ valueFields: true });
    const acme = fake.org({ name: 'Acme' });
    const entry = fake.entry(acme.id);
    const row = fake.value({ fieldId: STATUS, entityId: acme.id, entityType: 1, listEntryId: entry.id, value: 'Current Dealflow' });
    await adapterOn(fake).updateRecord({
      recordType: 'List Entry — Master Deals List',
      externalId: String(entry.id),
      fields: { Status: cleared },
      parentLinks: [],
      mutationContext: MUTATION,
    });
    expect(sent(fake)).toEqual([`DELETE /field-values/${row.id}`]);
    expect(fake.values.has(row.id)).toBe(false);
  });
});
