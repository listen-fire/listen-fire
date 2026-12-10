// How many records an edge holds reaches the checker's catalog as `holds`,
// from the module's `cardinality` and `neverEmpty`; saying nothing is many.

import type { SchemaEntryPoint, SchemaReferenceDescriptor, SchemaTypeDescriptor } from 'engine-contracts/catalog';
import { instanceSchemaFromDescriptors } from '../movement/schema_projection';

const entries: SchemaEntryPoint[] = [{ typeId: 'row', displayName: 'Row', writable: false, readable: true }];

const edgeOf = (declared: Partial<SchemaReferenceDescriptor>) => {
  const row: SchemaTypeDescriptor = {
    typeId: 'row',
    displayName: 'Row',
    fields: [],
    references: [{ fieldId: 'owner', name: 'Owner', targetTypeId: 'row', cardinality: 'many', direction: 'outgoing', ...declared }],
  };
  const projected = instanceSchemaFromDescriptors({
    adapterType: 'rows',
    entries,
    descriptors: new Map([['row', row]]),
    supportsInPlaceUpdate: false,
  });
  return projected.schema.positions['Row'].edges['Owner'];
};

describe('an edge that says how many records it holds', () => {
  it('many projects nothing', () => {
    expect(edgeOf({ cardinality: 'many' })).not.toHaveProperty('holds');
  });

  it('one projects oneOrZero', () => {
    expect(edgeOf({ cardinality: 'one' }).holds).toBe('oneOrZero');
  });

  it('one that is never empty projects one', () => {
    expect(edgeOf({ cardinality: 'one', neverEmpty: true }).holds).toBe('one');
  });

  it('an incoming edge carries its count as declared', () => {
    expect(edgeOf({ cardinality: 'one', neverEmpty: true, direction: 'incoming' }).holds).toBe('one');
  });
});
