import { BaseAdapter } from '../adapter/base';

import type { SchemaEntryPoint, SchemaTypeDescriptor, TriggerType } from 'engine-contracts';

const entry = (typeId: string, displayName: string): SchemaEntryPoint => ({
  typeId,
  displayName,
  writable: true,
  readable: true,
});

class Demo extends BaseAdapter {
  readonly adapterType = 'demo';
  readonly supportedTriggers: readonly TriggerType[] = [];

  constructor(private readonly entries: SchemaEntryPoint[]) {
    super();
  }

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return this.entries;
  }

  async describe(): Promise<SchemaTypeDescriptor | null> {
    return null;
  }

  resolve(ref: string): Promise<string> {
    return this.resolveTypeRef(ref);
  }
}

describe('resolveTypeRef', () => {
  const twoBases = (): Demo =>
    new Demo([
      entry('tblA', 'Deals'),
      entry('tblB', 'Deals'),
      entry('tblC', 'Contacts'),
    ]);

  it('a display name two entries hold resolves to neither and names both', async () => {
    const adapter = twoBases();
    const refusal = await adapter.resolve('Deals').then(
      () => undefined,
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    expect(refusal).toBeDefined();
    expect(refusal).toContain('tblA');
    expect(refusal).toContain('tblB');
    expect(refusal).not.toContain('tblC');
  });

  it('a type id resolves to itself', async () => {
    const adapter = twoBases();
    await expect(adapter.resolve('tblA')).resolves.toBe('tblA');
    await expect(adapter.resolve('tblB')).resolves.toBe('tblB');
  });

  it('a type id wins over a display name the same string spells', async () => {
    const adapter = new Demo([entry('Deals', 'Deals'), entry('tblB', 'Deals')]);
    await expect(adapter.resolve('Deals')).resolves.toBe('Deals');
  });

  it('a display name one entry holds resolves to that entry id', async () => {
    const adapter = twoBases();
    await expect(adapter.resolve('Contacts')).resolves.toBe('tblC');
  });

  it('a ref no entry holds is passed through for describe to answer', async () => {
    const adapter = twoBases();
    await expect(adapter.resolve('Unknown')).resolves.toBe('Unknown');
  });
});
