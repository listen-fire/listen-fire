// One id is one type. A host that projects entries itself, without
// `introspectAdapter`, is refused two different types under one id in the
// same words as the tool, rather than given the first and told nothing.

import type { SchemaEntryPoint } from 'engine-contracts/catalog';
import { instanceSchemaFromDescriptors } from '../movement/schema_projection';

const deals: SchemaEntryPoint = { typeId: 'tblD1', displayName: 'Deals', writable: true, readable: true };

const projected = (entries: SchemaEntryPoint[]) => instanceSchemaFromDescriptors({ adapterType: 'crm', entries, descriptors: new Map(), supportsInPlaceUpdate: false });

describe('two entries under one id, projected directly', () => {
  it('refuses two different types, in the words of the tool', () => {
    expect(() => projected([deals, { ...deals, displayName: 'Orders' }])).toThrow("crm lists two different types under the id 'tblD1' ('Deals' and 'Orders'): give each type its own id");
  });

  it('refuses entries that differ in anything else too, not only in their names', () => {
    expect(() => projected([deals, { ...deals, readable: false }])).toThrow("crm lists two different types under the id 'tblD1' ('Deals' and 'Deals')");
  });

  it('reads one type listed twice alike as one, whatever order its members come in', () => {
    const reordered: SchemaEntryPoint = { readable: true, writable: true, displayName: 'Deals', typeId: 'tblD1' };
    expect(Object.keys(projected([deals, reordered]).schema.positions)).toEqual(['tblD1']);
  });
});
