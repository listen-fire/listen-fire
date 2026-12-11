// Two fields of one display name: a read resolves to the first, a write is
// held to the last (its type, functions, docs), and the name is required when
// any writable field of it is — as the Rust projection in crates/lf says.

import type { SchemaEntryPoint, SchemaFieldDescriptor, SchemaTypeDescriptor } from 'engine-contracts/catalog';
import { instanceSchemaFromDescriptors } from '../movement/schema_projection';

const entries: SchemaEntryPoint[] = [{ typeId: 'msg', displayName: 'Message', writable: true, readable: true }];

const body = (fieldId: string, rest: Partial<SchemaFieldDescriptor>): SchemaFieldDescriptor =>
  ({ fieldId, displayName: 'Body', kind: 'string', ...rest }) as SchemaFieldDescriptor;

const projectedWith = (fields: SchemaFieldDescriptor[]) => {
  const descriptor: SchemaTypeDescriptor = {
    typeId: 'msg',
    displayName: 'Message',
    fields: [{ fieldId: 't', displayName: 'Title', kind: 'string', writable: true }, ...fields],
    references: [],
  } as SchemaTypeDescriptor;
  return instanceSchemaFromDescriptors({
    adapterType: 'chat',
    entries,
    descriptors: new Map([['msg', descriptor]]),
    supportsInPlaceUpdate: false,
  });
};

const fn = (name: string) => ({ name, displayName: 'Compose', summary: 's', params: [] });

describe('a display name two fields share', () => {
  it('reads the first and writes the last, and says so', () => {
    const projected = projectedWith([
      body('a', { writable: true, required: true, functions: [fn('FIRST_ONE')] } as Partial<SchemaFieldDescriptor>),
      body('b', { kind: 'number', writable: true, functions: [fn('LAST_ONE')] } as Partial<SchemaFieldDescriptor>),
    ]);
    const shape = projected.schema.writableRoots['Message'];
    expect(shape.fieldFunctions).toEqual({ Body: ['LAST_ONE'] });
    expect(shape.fields['Body']).toEqual('number');
    expect(projected.schema.positions['Message'].properties['Body']).toEqual('text');
    expect(projected.notes.some((n) => n.endsWith('reads resolve to the first, writes to the last'))).toBe(true);
  });

  it.each([
    [false, false, false],
    [true, false, true],
    [false, true, true],
    [true, true, true],
  ])('is required when any writable field of it is (first %s, last %s)', (first, last, required) => {
    const shape = projectedWith([
      body('a', { writable: true, required: first }),
      body('b', { writable: true, required: last }),
    ]).schema.writableRoots['Message'];
    expect(shape.requiredFields?.includes('Body') ?? false).toBe(required);
  });

  it('stays required when a later field of it cannot be written', () => {
    const shape = projectedWith([
      body('a', { writable: true, required: true }),
      body('b', { writable: false, required: false }),
    ]).schema.writableRoots['Message'];
    expect(shape.requiredFields).toContain('Body');
  });
});
