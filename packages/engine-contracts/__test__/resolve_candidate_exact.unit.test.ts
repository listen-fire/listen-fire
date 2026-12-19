// A resolveEntity candidate may say its target's own rule found it (`exact`).
import { LANGUAGE_VERSION } from 'movement-lang';

import { WireResolveEntityResult, arbitrateWithoutJudge, type UniquenessConstraints } from '../index';

const fuzzyName: UniquenessConstraints = { any: [{ all: [{ field: 'name', fuzzy: true }] }] };
const byName: UniquenessConstraints = { any: [{ all: [{ field: 'name' }] }] };
const languageVersion = LANGUAGE_VERSION;
const asserted = { name: 'Acme' };

describe('arbitrateWithoutJudge reads a candidate\'s exact', () => {
  it('a candidate the target calls exact is taken', () => {
    const taken = arbitrateWithoutJudge({
      asserted,
      candidates: [{ data: { name: 'acme.example' }, exact: true }],
      constraints: fuzzyName,
      languageVersion,
    });
    expect(taken).toBe(0);
  });

  it('one exact candidate beside near ones is taken', () => {
    const taken = arbitrateWithoutJudge({
      asserted,
      candidates: [{ data: { name: 'Acme Holdings' }, exact: false }, { data: { name: 'acme.example' }, exact: true }],
      constraints: fuzzyName,
      languageVersion,
    });
    expect(taken).toBe(1);
  });

  it('a candidate the target calls not exact is never taken alone', () => {
    const decide = (constraints: UniquenessConstraints) =>
      arbitrateWithoutJudge({ asserted, candidates: [{ data: { name: 'Acme' }, exact: false }, { data: { name: 'x' }, exact: false }], constraints, languageVersion });
    expect(decide(byName)).toBeUndefined();
    expect(
      arbitrateWithoutJudge({ asserted, candidates: [{ data: { name: 'Acme' }, exact: false }], constraints: fuzzyName, languageVersion }),
    ).toBeUndefined();
  });

  it('two exact candidates go to the judge', () => {
    const taken = arbitrateWithoutJudge({
      asserted,
      candidates: [{ data: { name: 'a' }, exact: true }, { data: { name: 'b' }, exact: true }],
      constraints: fuzzyName,
      languageVersion,
    });
    expect(taken).toBeUndefined();
  });

  it('a candidate that says nothing is compared as before', () => {
    expect(arbitrateWithoutJudge({ asserted, candidates: [{ data: { name: 'ACME' } }], constraints: byName, languageVersion })).toBe(0);
  });

  it('an exact that is not a boolean is refused by name', () => {
    expect(() =>
      arbitrateWithoutJudge({ asserted, candidates: [{ data: { name: 'Acme' }, exact: 'yes' }], constraints: fuzzyName, languageVersion }),
    ).toThrow('"exact" is "yes", not true or false');
  });
});

describe('WireResolveEntityResult', () => {
  it('keeps exact on a candidate', () => {
    const candidate = { adapterType: 'crm', externalId: '5003', data: { Name: 'Veltha' }, exact: true };
    expect(WireResolveEntityResult.parse({ candidates: [candidate] })).toEqual({ candidates: [candidate] });
  });

  it('refuses an exact that is not a boolean', () => {
    const candidate = { adapterType: 'crm', externalId: '5003', data: {}, exact: 'yes' };
    expect(() => WireResolveEntityResult.parse({ candidates: [candidate] })).toThrow();
  });
});
