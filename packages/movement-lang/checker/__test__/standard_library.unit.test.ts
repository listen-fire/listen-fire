// The built-in table through the engine artifact's `standard_library` export
// (crates/movement-checker/src/types/stdlib.rs): read whole, every entry
// validated at the boundary, and the same rows on every call.

import { READABLE_PARAM_TYPE, standardLibraryTable } from '../standard_library';

describe('standardLibraryTable', () => {
  const table = standardLibraryTable();

  it('round-trips the Rust table through the wasm', () => {
    expect(table.length).toBeGreaterThan(50);
    expect(table.find((b) => b.name === 'SPLIT')).toEqual({
      name: 'SPLIT',
      params: [
        { name: 'text', type: 'text' },
        { name: 'separator', type: 'text', optional: true },
      ],
      returns: 'text[]',
      summary: 'text cut into its trimmed, non-empty parts',
    });
    expect(table.find((b) => b.name === 'COALESCE')?.params).toEqual([{ name: 'values', type: 'any', rest: true }]);
    expect(table.find((b) => b.name === 'URL.HOST')?.returns).toBe('text | null');
  });

  it('gives every built-in a summary, and marks the retired ones', () => {
    for (const b of table) expect(b.summary.length).toBeGreaterThan(0);
    expect(table.filter((b) => b.summary.startsWith('RETIRED')).map((b) => b.name)).toEqual([
      'TOSTRING',
      'TONUMBER',
      'DATE',
      'DATETIME',
      'SUM',
      'AVG',
      'MIN',
      'MAX',
      'AI',
      'KG_EXISTS',
      'KG_VALUE',
      'EXTRACT_VALUE',
    ]);
  });

  it('takes the typed lists the Rust answers, and reads each as a program writes it', () => {
    expect(table.find((b) => b.name === 'NUMBER.SUM')?.params).toEqual([{ name: 'list', type: 'numberList' }]);
    expect(READABLE_PARAM_TYPE.numberList).toBe('number[]');
    expect(READABLE_PARAM_TYPE.textList).toBe('text[]');
  });

  it('is read once', () => {
    expect(standardLibraryTable()).toBe(table);
  });
});
