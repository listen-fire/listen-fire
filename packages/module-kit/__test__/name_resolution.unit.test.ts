import { adapterNameResolver, memoizedResolver, naturalName } from '../adapter/name_resolution';

import type { SchemaEntryPoint, SchemaTypeDescriptor } from 'engine-contracts';

const entry = (typeId: string, displayName: string): SchemaEntryPoint => ({
  typeId,
  displayName,
  writable: true,
  readable: true,
});

const descriptor = (typeId: string, fieldId: string, edgeFieldId: string): SchemaTypeDescriptor =>
  ({
    typeId,
    displayName: 'Deals',
    fields: [{ fieldId, displayName: 'Stage', type: 'text' }],
    references: [{ fieldId: edgeFieldId, name: 'Owner', targetTypeId: 'x' }],
  }) as unknown as SchemaTypeDescriptor;

const twoBases = () => {
  const entries = [entry('tblA', 'Deals'), entry('tblB', 'Deals'), entry('tblC', 'Contacts')];
  const descriptors = new Map<string, SchemaTypeDescriptor>([
    ['tblA', descriptor('tblA', 'fldA', 'lnkA')],
    ['tblB', descriptor('tblB', 'fldB', 'lnkB')],
  ]);
  return { entries, descriptors };
};

const refusalOf = (run: () => unknown): string | undefined => {
  try {
    run();
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
  return undefined;
};

describe('adapterNameResolver over two types that show one name', () => {
  const resolver = () => adapterNameResolver(twoBases());
  const deals = naturalName('Deals');
  const stage = naturalName('Stage');
  const owner = naturalName('Owner');

  it('a field looked up by each type id answers that type own field', () => {
    expect(resolver().fieldId(naturalName('tblA'), stage)).toBe('fldA');
    expect(resolver().fieldId(naturalName('tblB'), stage)).toBe('fldB');
  });

  it('an edge looked up by each type id answers that type own edge', () => {
    expect(resolver().edgeReadId(naturalName('tblA'), owner)).toBe('lnkA');
    expect(resolver().edgeReadId(naturalName('tblB'), owner)).toBe('lnkB');
    expect(resolver().edgeWriteName(naturalName('tblB'), owner)).toBe('Owner');
  });

  it('the type id of an id is itself', () => {
    expect(resolver().typeId(naturalName('tblA'))).toBe('tblA');
    expect(resolver().collectionTypeId(naturalName('tblB'))).toBe('tblB');
  });

  it('the name both types show is refused, naming both, for type, field, edge and collection', () => {
    const r = resolver();
    for (const run of [
      () => r.typeId(deals),
      () => r.collectionTypeId(deals),
      () => r.fieldId(deals, stage),
      () => r.edgeReadId(deals, owner),
      () => r.edgeWriteName(deals, owner),
    ]) {
      const refusal = refusalOf(run);
      expect(refusal).toBeDefined();
      expect(refusal).toContain('tblA');
      expect(refusal).toContain('tblB');
      expect(refusal).not.toContain('tblC');
    }
  });

  it('the try variants refuse the repeated name too, and answer undefined for a name no entry holds', () => {
    const r = resolver();
    for (const run of [
      () => r.tryFieldId(deals, stage),
      () => r.tryEdgeReadId(deals, owner),
      () => r.tryEdgeWriteName(deals, owner),
    ]) {
      expect(refusalOf(run)).toContain('tblA');
    }
    expect(r.tryFieldId(naturalName('Nothing'), stage)).toBeUndefined();
    expect(r.tryEdgeReadId(naturalName('Nothing'), owner)).toBeUndefined();
    expect(r.tryFieldId(naturalName('tblA'), naturalName('Missing'))).toBeUndefined();
  });

  it('a name one entry holds still resolves to that entry', () => {
    const r = adapterNameResolver({
      entries: [entry('tblA', 'Deals'), entry('tblC', 'Contacts')],
      descriptors: new Map([['tblA', descriptor('tblA', 'fldA', 'lnkA')]]),
    });
    expect(r.typeId(deals)).toBe('tblA');
    expect(r.fieldId(deals, stage)).toBe('fldA');
  });
});

describe('a module whose ids differ from its names and never repeat', () => {
  const stripeShaped = () => ({
    entries: [entry('stripe:customer', 'Customer'), entry('stripe:invoice', 'Invoice')],
    descriptors: new Map<string, SchemaTypeDescriptor>([
      ['stripe:customer', descriptor('stripe:customer', 'email', 'invoices')],
      ['stripe:invoice', descriptor('stripe:invoice', 'total', 'customer')],
    ]),
  });

  it('resolves a field and an edge by id and by name to the same answer', () => {
    const r = adapterNameResolver(stripeShaped());
    const stage = naturalName('Stage');
    const owner = naturalName('Owner');
    expect(r.fieldId(naturalName('stripe:customer'), stage)).toBe(r.fieldId(naturalName('Customer'), stage));
    expect(r.fieldId(naturalName('Customer'), stage)).toBe('email');
    expect(r.edgeReadId(naturalName('stripe:invoice'), owner)).toBe(r.edgeReadId(naturalName('Invoice'), owner));
    expect(r.typeId(naturalName('Customer'))).toBe('stripe:customer');
    expect(r.collectionTypeId(naturalName('Invoice'))).toBe('stripe:invoice');
  });
});

describe('memoizedResolver over two types that show one name', () => {
  const described: string[] = [];
  const introspect = () => {
    described.length = 0;
    const { entries, descriptors } = twoBases();
    return {
      listEntryPoints: async () => entries,
      describe: async (ref: string) => {
        described.push(ref);
        return descriptors.get(ref) ?? null;
      },
    };
  };

  it('a scope that names each type id describes each, and each answers its own field', async () => {
    const resolve = memoizedResolver(introspect());
    const r = await resolve({ types: ['tblA', 'tblB'] });
    expect(described.sort()).toEqual(['tblA', 'tblB']);
    expect(r.fieldId(naturalName('tblA'), naturalName('Stage'))).toBe('fldA');
    expect(r.fieldId(naturalName('tblB'), naturalName('Stage'))).toBe('fldB');
  });

  it('a scope that names the repeated name is refused, naming both', async () => {
    const resolve = memoizedResolver(introspect());
    const refusal = await resolve({ types: ['Deals'] }).then(
      () => undefined,
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    expect(refusal).toContain('tblA');
    expect(refusal).toContain('tblB');
    expect(described).toEqual([]);
  });

  it('a scope that names a name no entry holds is passed on as it is', async () => {
    const resolve = memoizedResolver(introspect());
    await resolve({ types: ['somewhere'] });
    expect(described).toEqual(['somewhere']);
  });
});
