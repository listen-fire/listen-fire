// What a system may refuse a write of a record type with reaches the checker's
// catalog as `refusals`, by the type's name, whether or not the type has a
// position; a descriptor that says one badly is refused by name.

import type { SchemaEntryPoint, SchemaTypeDescriptor } from 'engine-contracts/catalog';
import { schemaTypeDescriptorSchema } from 'engine-contracts/catalog';
import { instanceSchemaFromDescriptors } from '../movement/schema_projection';

const company = (extra: Partial<SchemaTypeDescriptor>): SchemaTypeDescriptor => ({
  typeId: 'co',
  displayName: 'Company',
  fields: [],
  references: [],
  ...extra,
});

const project = (descriptor: SchemaTypeDescriptor, entry: Partial<SchemaEntryPoint> = {}) =>
  instanceSchemaFromDescriptors({
    adapterType: 'crm',
    entries: [{ typeId: 'co', displayName: 'Company', writable: true, readable: true, ...entry }],
    descriptors: new Map([['co', descriptor]]),
    supportsInPlaceUpdate: false,
  }).schema;

describe('refusals on a descriptor', () => {
  it('reach the instance schema, keyed by the type', () => {
    const schema = project(
      company({
        refusals: [
          {
            kind: 'LegalHold',
            description: 'A hold forbids it.',
            fields: { 'Rule text': { kind: 'string' }, Until: { kind: 'date' }, Ids: { kind: 'number', cardinality: 'many' } },
          },
          { kind: 'Locked' },
        ],
      }),
    );
    expect(schema.refusals).toEqual({
      Company: [
        { kind: 'LegalHold', description: 'A hold forbids it.', fields: { 'Rule text': 'text', Until: 'date', Ids: { kind: 'list', of: 'number' } } },
        { kind: 'Locked', fields: {} },
      ],
    });
  });

  it('ride a type that is only written, which has no position', () => {
    const schema = project(company({ refusals: [{ kind: 'Locked' }] }), { readable: false });
    expect(schema.positions).not.toHaveProperty('Company');
    expect(schema.refusals).toEqual({ Company: [{ kind: 'Locked', fields: {} }] });
  });

  it('say nothing, when there are none, in the schema', () => {
    expect(project(company({}))).not.toHaveProperty('refusals');
    expect(project(company({ refusals: [] }))).not.toHaveProperty('refusals');
  });
});

describe('a descriptor whose refusals are said badly', () => {
  const refused = (refusals: SchemaTypeDescriptor['refusals']): string[] => {
    const parsed = schemaTypeDescriptorSchema.safeParse(company({ refusals }));
    return parsed.success ? [] : parsed.error.issues.map((issue) => issue.message);
  };

  it('is refused by name when a field is named Message', () => {
    expect(refused([{ kind: 'LegalHold', fields: { Message: { kind: 'string' } } }])).toEqual([
      "'co' refusal 'LegalHold' has a field named 'Message': every refusal already carries a Kind and a Message, so name the field otherwise",
    ]);
  });

  it('is refused when a field is named Kind', () => {
    expect(refused([{ kind: 'LegalHold', fields: { Kind: { kind: 'string' } } }])).toHaveLength(1);
  });

  it('is refused when a kind is empty or repeated', () => {
    expect(refused([{ kind: '' }])).toEqual(["'co' declares a refusal with no kind: name each refusal by the kind a program handles it as"]);
    expect(refused([{ kind: 'A' }, { kind: 'A' }])).toEqual(["'co' refusal 'A' is declared twice: one kind, one meaning"]);
  });

  it('is refused when two kinds give one field two types, and not when they agree', () => {
    expect(refused([{ kind: 'A', fields: { Until: { kind: 'date' } } }, { kind: 'B', fields: { Until: { kind: 'string' } } }])).toEqual([
      "'co' refusals 'A' and 'B' both have a field 'Until', of date and of text: give the field one type, or name them apart",
    ]);
    expect(refused([{ kind: 'A', fields: { Until: { kind: 'date' } } }, { kind: 'B', fields: { Until: { kind: 'date' } } }])).toEqual([]);
  });

  it('is refused when a field is of a kind a refusal cannot carry', () => {
    expect(refused([{ kind: 'A', fields: { Blob: { kind: 'json' } } }])).toEqual([
      "'co' refusal 'A' field 'Blob' is of kind 'json': a refusal field is text (string), number, boolean, date or datetime, or a list of one of them",
    ]);
  });
});
