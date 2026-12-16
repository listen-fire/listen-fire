import { changeArrivals, type ChangedObject, type ChangedRecord } from '../changes';

// The ids a poll mints name an update by a digest of the value, and a saved
// program's listens and the host's duplicate check hold those ids. Each
// expected digest below was made by the Node `createHash('sha256')` code that
// minted them before the kit's hashing took over.
const object: ChangedObject = { id: 'obj-1', name: 'Deals', singular: 'Deal', slug: 'deals' };

const table: { name: string; record: ChangedRecord | null; digest: string }[] = [
  { name: 'no record at all', record: null, digest: '74234e98afe7498f' },
  { name: 'empty values', record: { values: {} }, digest: '44136fa355b3678a' },
  { name: 'an empty list', record: { values: { name: [] } }, digest: '5869fa6667a9c7f8' },
  { name: 'an empty string', record: { values: { name: '' } }, digest: '1390696a77e5d6f4' },
  { name: 'ascii text', record: { values: { name: [{ value: 'Acme Corp', active_from: '2026-01-02T03:04:05.000Z' }] } }, digest: 'bcf8e3d6b5c41b8f' },
  { name: 'accented text', record: { values: { name: [{ value: 'Café Zoë — naïve façade' }] } }, digest: 'c5a487e53cd43513' },
  { name: 'text in another script', record: { values: { name: [{ value: '日本語のテキスト' }] } }, digest: '20db6c51b4b306e8' },
  { name: 'an emoji beyond the basic plane', record: { values: { name: [{ value: 'deal 😀 won 🎉' }] } }, digest: '0db5eae54ed284ca' },
  { name: 'a lone surrogate', record: { values: { name: ['\ud800 half'] } }, digest: 'b6e78e8cf1ade787' },
  { name: 'quotes, backslashes and control characters', record: { values: { note: ['say "hi"\\\n\t\u0001'] } }, digest: '16ed840353d185f9' },
  { name: 'numbers and booleans', record: { values: { amount: [{ currency_value: 12345.678, ok: true, none: null }] } }, digest: '7b32fb076c07f02a' },
  { name: 'nested records', record: { values: { people: [{ target_object: 'people', target_record_id: 'r-1', extra: { deep: [1, [2, [3]]] } }] } }, digest: 'e9fe9fb3ee7e2c38' },
  { name: 'a long value', record: { values: { notes: [{ value: 'lorem ipsum dolor sit amet '.repeat(2000) }] } }, digest: 'eedab0ba8dda232c' },
  { name: 'a long value in another script', record: { values: { notes: [{ value: '長い文章'.repeat(5000) }] } }, digest: '7137fe09ea0c1331' },
];

async function idOf(record: ChangedRecord | null): Promise<string> {
  const arrivals = await changeArrivals(
    { webhook_id: 'w', events: [{ event_type: 'record.updated', id: { workspace_id: 'ws', object_id: 'obj-1', record_id: 'rec-1', attribute_id: 'attr-1' } }] },
    { object: async () => object, attributes: async () => [], record: async () => record },
  );
  expect(arrivals).toHaveLength(1);
  return arrivals[0]!.identity;
}

describe('the id of an update', () => {
  it.each(table)('is the same digest as before for $name', async ({ record, digest }) => {
    expect(await idOf(record)).toBe(`obj-1:rec-1:updated:attr-1:${digest}`);
  });

  it('has a table of more than twelve inputs, each with its own digest', () => {
    expect(table.length).toBeGreaterThanOrEqual(12);
    expect(new Set(table.map((row) => row.digest)).size).toBe(table.length);
  });
});
