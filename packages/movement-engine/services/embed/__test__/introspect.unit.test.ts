// What `introspectAdapter` refuses of an adapter's answers, in the words
// listen-fire's describe uses: it zod-parses nothing the adapter says, so these
// refusals are the only ones an embedder's catalog build meets.

import type { SchemaEntryPoint, SchemaFieldDescriptor } from 'engine-contracts/catalog';

import type { Adapter } from '../../translation_graph/adapter';
import { introspectAdapter } from '../introspect';

const MANIFEST = { adapterType: 'cron', methods: [] };

function cron(entry: object, fields: object[]): Adapter {
  // The answers arrive as JSON from a module: declared as written, not as the schema would have let them be.
  const entries: SchemaEntryPoint[] = JSON.parse(JSON.stringify([{ typeId: 'tick', displayName: 'Tick', collectionName: 'Ticks', writable: false, readable: false, listenable: true, ...entry }]));
  const described: SchemaFieldDescriptor[] = JSON.parse(JSON.stringify(fields));
  return {
    adapterType: 'cron',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => entries,
    describe: async (typeId) => (typeId === 'tick' ? { typeId: 'tick', displayName: 'Tick', fields: described, references: [] } : null),
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    createRecord: async () => ({ adapterType: 'cron', externalId: 'r1', recordType: 'Tick', data: {} }),
    updateRecord: async () => {
      throw new Error('not used');
    },
    deleteRecord: async () => ({}),
  };
}

const UNNAMED = { fieldId: 'schedule', displayName: 'Schedule', kind: 'owned', writable: false, required: false };
const SCHEDULE = { ...UNNAMED, owned: { name: 'Cron' } };

describe('introspectAdapter', () => {
  it('reads an owned scalar the adapter names', async () => {
    const { schema } = await introspectAdapter(cron({}, [SCHEDULE]), MANIFEST);
    expect(schema.positions.tick?.properties.Schedule).toEqual({ kind: 'owned', name: 'Cron', owner: 'cron' });
  });

  it('refuses an owned field that names no scalar, naming the field', async () => {
    await expect(introspectAdapter(cron({}, [UNNAMED]), MANIFEST)).rejects.toThrow(
      "cron describes 'tick': 'Schedule' is of kind 'owned' but declares no 'owned.name': name the scalar its adapter parses",
    );
  });

  it('reads a record a field holds as the record of its type, named as the schema knows it', async () => {
    const held = { fieldId: 'last', displayName: 'Last', kind: 'record', record: { typeId: 'tick' }, mayBeAbsent: true, writable: false, required: false };
    const { schema } = await introspectAdapter(cron({}, [SCHEDULE, held]), MANIFEST);
    expect(schema.positions.tick?.properties.Last).toEqual({ kind: 'maybeAbsent', of: { kind: 'record', position: { kind: 'position', position: 'tick' } } });
  });

  it('refuses a record field that names no type, naming the field', async () => {
    const unnamed = { fieldId: 'last', displayName: 'Last', kind: 'record', writable: false, required: false };
    await expect(introspectAdapter(cron({}, [SCHEDULE, unnamed]), MANIFEST)).rejects.toThrow(
      "cron describes 'tick': 'Last' is of kind 'record' but declares no 'record.typeId': name the type of the record it holds",
    );
  });

  it('refuses a listening declaration that cannot mean what it says, naming the entry point', async () => {
    await expect(introspectAdapter(cron({ delivery: 'pushed' }, [SCHEDULE]), MANIFEST)).rejects.toThrow(
      `cron lists 'tick': 'Ticks' declares delivery "pushed", which is none of 'connection', 'scope' or 'polled'`,
    );
  });

  it('refuses two different types listed under one id, in the words of the tool, and reads one type listed twice as one', async () => {
    const listing = (second: object): Adapter => {
      const adapter = cron({}, [SCHEDULE]);
      const first = { typeId: 'tick', displayName: 'Tick', collectionName: 'Ticks', writable: false, readable: false, listenable: true };
      const answered: SchemaEntryPoint[] = JSON.parse(JSON.stringify([first, { ...first, ...second }]));
      return { ...adapter, listEntryPoints: async () => answered };
    };
    await expect(introspectAdapter(listing({ displayName: 'Beat' }), MANIFEST)).rejects.toThrow(
      "cron lists two different types under the id 'tick' ('Tick' and 'Beat'): give each type its own id",
    );
    const { schema } = await introspectAdapter(listing({}), MANIFEST);
    expect(Object.keys(schema.positions)).toEqual(['tick']);
    const reordered = cron({}, [SCHEDULE]);
    const entries = await reordered.listEntryPoints();
    const [first] = entries;
    const backwards = Object.fromEntries(Object.entries(first ?? {}).reverse());
    await expect(introspectAdapter({ ...reordered, listEntryPoints: async () => [...entries, JSON.parse(JSON.stringify(backwards))] }, MANIFEST)).resolves.toBeDefined();
  });
});
