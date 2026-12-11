import { spellParamType } from '../parser/ast';

const span = { start: { line: 1, col: 1 }, end: { line: 1, col: 1 } };

describe('spellParamType', () => {
  it('spells a type that may be absent with its bar', () => {
    expect(spellParamType({ graph: 'number', nullable: true, span })).toBe('number | null');
    expect(spellParamType({ graph: 'crm', hopsRaw: '-[:Companies]->', nullable: true, span })).toBe('crm-[:Companies]-> | null');
    expect(spellParamType({ graph: 'crm', hopsRaw: '-[:Company]->', field: 'Stage', nullable: true, span })).toBe('crm-[:Company]->.Stage | null');
  });

  it('spells a type without the flag as before', () => {
    expect(spellParamType({ graph: 'number', span })).toBe('number');
    expect(spellParamType({ graph: 'crm', hopsRaw: '-[:Companies]->', span })).toBe('crm-[:Companies]->');
  });
});
