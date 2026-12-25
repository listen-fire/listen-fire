// A union's members in the one order both hosts place them in: a listen over
// the union keeps each member's state by the member's place. The cases are the
// ones crates/lf schema.rs reads too.

import { schemaEntryPointSchema, schemaTypeDescriptorSchema } from 'engine-contracts/catalog';
import { instanceSchemaFromDescriptors } from '../movement/schema_projection';
import cases from './union_order.cases.json';

describe("a union's members", () => {
  const projected = instanceSchemaFromDescriptors({
    adapterType: 'crm',
    entries: cases.entries.map((e) => schemaEntryPointSchema.parse(e)),
    descriptors: new Map(Object.entries(cases.descriptors).map(([typeId, d]) => [typeId, schemaTypeDescriptorSchema.parse(d)])),
    supportsInPlaceUpdate: false,
  });

  it.each(cases.cases)('are placed by the names they show: $name', ({ edge, members }) => {
    const target = projected.schema.positions['tblCo']?.edges[edge]?.target;
    expect(target).toBeDefined();
    expect(projected.schema.unions?.[target ?? '']).toEqual(members);
  });
});
