// A type whose records its system updates in place but never creates still
// has fields an update takes. Its shape goes in `updateShapes`, apart from
// `writableRoots` and `createShapes`, whose membership says a create is
// allowed. The three registries stay disjoint.

import type { SchemaEntryPoint, SchemaTypeDescriptor } from 'engine-contracts/catalog';
import { instanceSchemaFromDescriptors } from '../movement/schema_projection';

const accent: SchemaTypeDescriptor['fields'][number] = {
  fieldId: 'Accent',
  displayName: 'Accent',
  kind: 'enum',
  enumValues: ['lime', 'red'],
  writable: true,
  required: false,
};

const descriptors = new Map<string, SchemaTypeDescriptor>([
  ['Theme', { typeId: 'Theme', displayName: 'Theme', fields: [accent], references: [] }],
  [
    'Page',
    {
      typeId: 'Page',
      displayName: 'Page',
      fields: [accent],
      references: [{ fieldId: 'blocks', name: 'Blocks', targetTypeId: 'Block', cardinality: 'many', direction: 'outgoing', writable: true }],
    },
  ],
  ['Block', { typeId: 'Block', displayName: 'Block', fields: [accent], references: [] }],
]);

const entries: SchemaEntryPoint[] = [
  { typeId: 'Theme', displayName: 'Theme', writable: false, readable: true, listenable: true },
  { typeId: 'Page', displayName: 'Page', writable: true, readable: true },
  { typeId: 'Block', displayName: 'Block', writable: false, readable: false },
];

describe('a type updated in place but never created', () => {
  const { schema } = instanceSchemaFromDescriptors({ adapterType: 'page', entries, descriptors, supportsInPlaceUpdate: true });

  it('files its shape under updateShapes, and nowhere a create reads', () => {
    expect(Object.keys(schema.updateShapes ?? {})).toEqual(['Theme']);
    expect(schema.updateShapes?.['Theme']?.fields).toEqual({ Accent: { kind: 'enum', options: ['lime', 'red'] } });
    expect(schema.writableRoots['Theme']).toBeUndefined();
    expect(schema.createShapes?.['Theme']).toBeUndefined();
  });

  it('leaves the creatable types where they were', () => {
    expect(Object.keys(schema.writableRoots)).toEqual(['Page']);
    expect(Object.keys(schema.createShapes ?? {})).toEqual(['Block']);
  });

  it('has no update shape where its system cannot update in place', () => {
    const fixed = instanceSchemaFromDescriptors({ adapterType: 'page', entries, descriptors, supportsInPlaceUpdate: false });
    expect(fixed.schema.updateShapes).toBeUndefined();
  });
});
