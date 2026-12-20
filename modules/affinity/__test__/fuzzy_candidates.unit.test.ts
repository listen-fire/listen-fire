// An organisation or person write that names `unique by (FUZZY …)` is answered
// by the module's exact rules first, each hit marked `exact: true`; with no hit,
// the near records go to the judge, workspace first, at most `judge_candidates`.

import type { ResolveEntityInput } from 'movement-engine/public/adapter';

import type { AffinityAPIClient } from '../api_client';
import { AffinityAmbiguousMatch, AffinityUnsearchableKey } from '../common';
import { AffinityOperations } from '../operations';
import { resolveEntity } from '../resolve';
import { DEFAULT_JUDGE_CANDIDATES, judgeCandidatesFrom } from '../settings';

type Org = { id: number; name: string; domain: string | null; domains: string[]; global: boolean };
type Person = { id: number; first_name: string; last_name: string; primary_email: string | null; emails: string[] };

const org = (id: number, name: string, extra: Partial<Org> = {}): Org => ({ id, name, domain: null, domains: [], global: false, ...extra });

function over(input: { orgs?: Org[]; people?: Person[] }) {
  const findManyOrganisations = jest.fn(async ({ search }: { search: string }) => {
    const term = search.toLowerCase();
    return (input.orgs ?? []).filter((o) => o.name.toLowerCase().includes(term) || o.domains.some((d) => d.toLowerCase().includes(term)));
  });
  const findManyPeople = jest.fn(async ({ search }: { search: string }) => {
    const term = search.toLowerCase();
    return (input.people ?? []).filter(
      (p) => `${p.first_name} ${p.last_name}`.toLowerCase().includes(term) || p.emails.some((e) => e.toLowerCase().includes(term)),
    );
  });
  const client = { findManyOrganisations, findManyPeople } as unknown as AffinityAPIClient;
  return { operations: new AffinityOperations(client), findManyOrganisations, findManyPeople };
}

const ORG = { entity: 'organization' } as const;
const PERSON = { entity: 'person' } as const;
const fuzzy = (...fields: string[]): ResolveEntityInput['constraints'] => ({ any: [{ all: fields.map((field) => ({ field, fuzzy: true })) }] });

const ask = (
  operations: AffinityOperations,
  options: { decoded: typeof ORG | typeof PERSON; record: Record<string, unknown>; constraints: ResolveEntityInput['constraints']; judgeCandidates?: number },
) =>
  resolveEntity({
    operations,
    decoded: options.decoded,
    judgeCandidates: () => options.judgeCandidates ?? DEFAULT_JUDGE_CANDIDATES,
    resolve: { recordType: options.decoded.entity === 'organization' ? 'Organization' : 'Person', record: options.record, candidates: [], constraints: options.constraints },
  });

describe('an exact rule answers one candidate marked exact', () => {
  it('a domain written with www and a scheme finds the company, exact', async () => {
    const { operations } = over({ orgs: [org(5003, 'Veltha', { domain: 'veltha.example', domains: ['veltha.example'] })] });
    const result = await ask(operations, { decoded: ORG, record: { name: 'Other', domain: 'https://www.veltha.example/' }, constraints: fuzzy('Name') });
    expect(result.candidates.map((c) => [c.externalId, c.exact])).toEqual([['5003', true]]);
  });

  it('a person found by an email is exact', async () => {
    const { operations } = over({ people: [{ id: 5004, first_name: 'Ada', last_name: 'Velt', primary_email: 'ada@x.example', emails: ['ada@x.example'] }] });
    const result = await ask(operations, { decoded: PERSON, record: { firstName: 'Zed', email: 'ADA@x.example' }, constraints: fuzzy('First name') });
    expect(result.candidates.map((c) => [c.externalId, c.exact])).toEqual([['5004', true]]);
  });

  it('a link the host already holds is exact', async () => {
    const { operations, findManyOrganisations } = over({});
    const result = await resolveEntity({
      operations,
      decoded: ORG,
      judgeCandidates: () => 10,
      resolve: {
        recordType: 'Organization',
        record: { name: 'Velth' },
        candidates: [{ node_id: 'n', external_id: '77', external_object_type: 'Organization', created_at: new Date() } as unknown as ResolveEntityInput['candidates'][number]],
        constraints: fuzzy('Name'),
      },
    });
    expect(result.candidates.map((c) => [c.externalId, c.exact])).toEqual([['77', true]]);
    expect(findManyOrganisations).not.toHaveBeenCalled();
  });

  it('two workspace companies named alike still refuse, with FUZZY written', async () => {
    const { operations } = over({ orgs: [org(1, 'Veltha'), org(2, 'Veltha')] });
    await expect(ask(operations, { decoded: ORG, record: { name: 'Veltha' }, constraints: fuzzy('Name') })).rejects.toBeInstanceOf(AffinityAmbiguousMatch);
  });
});

describe('near names go to the judge', () => {
  it('a near name answers the workspace record, then the global one, neither exact, each saying whether it is global', async () => {
    const { operations } = over({ orgs: [org(6001, 'Veltha Global Holdings', { global: true }), org(5003, 'Veltha')] });
    const result = await ask(operations, { decoded: ORG, record: { name: 'Velth' }, constraints: fuzzy('Name') });
    expect(result.candidates.map((c) => [c.externalId, c.exact, c.data.Global])).toEqual([
      ['5003', false, false],
      ['6001', false, true],
    ]);
    expect(result.candidates[0].data).toEqual({ Name: 'Veltha', Domain: null, Domains: [], Global: false });
  });

  it('a global company named exactly as written is a near candidate, not a hit', async () => {
    const { operations } = over({ orgs: [org(6001, 'Veltha Global Holdings', { global: true })] });
    const result = await ask(operations, { decoded: ORG, record: { name: 'Veltha Global Holdings' }, constraints: fuzzy('Name') });
    expect(result.candidates.map((c) => [c.externalId, c.exact])).toEqual([['6001', false]]);
  });

  it('with no FUZZY and no hit there is no candidate, and no near search', async () => {
    const { operations, findManyOrganisations } = over({ orgs: [org(5003, 'Veltha')] });
    const result = await ask(operations, { decoded: ORG, record: { name: 'Velth' }, constraints: { any: [{ all: [{ field: 'Name' }] }] } });
    expect(result.candidates).toEqual([]);
    expect(findManyOrganisations).toHaveBeenCalledTimes(1);
  });

  const twelve = Array.from({ length: 12 }, (_, i) => org(7000 + i, `Veltha ${i}`));

  it('twelve near names answer ten', async () => {
    const { operations } = over({ orgs: twelve });
    const result = await ask(operations, { decoded: ORG, record: { name: 'Veltha' }, constraints: fuzzy('Name') });
    expect(result.candidates).toHaveLength(10);
  });

  it('the setting lowers it to three', async () => {
    const { operations } = over({ orgs: twelve });
    const result = await ask(operations, { decoded: ORG, record: { name: 'Veltha' }, constraints: fuzzy('Name'), judgeCandidates: 3 });
    expect(result.candidates.map((c) => c.externalId)).toEqual(['7000', '7001', '7002']);
  });

  it('the first and last name are searched joined by one space; a person holding only other emails is dropped when an email is written', async () => {
    const { operations, findManyPeople } = over({
      people: [
        { id: 1, first_name: 'Ada', last_name: 'Velton', primary_email: 'a@other.example', emails: ['a@other.example'] },
        { id: 2, first_name: 'Ada', last_name: 'Veltman', primary_email: null, emails: [] },
      ],
    });
    const result = await ask(operations, { decoded: PERSON, record: { firstName: 'Ada', lastName: 'Velt', email: 'ada@x.example' }, constraints: fuzzy('First name', 'Last name') });
    expect(findManyPeople).toHaveBeenLastCalledWith(expect.objectContaining({ search: 'Ada Velt' }));
    expect(result.candidates.map((c) => [c.externalId, c.exact])).toEqual([['2', false]]);
  });
});

describe('a name hit whose domain contradicts the written one', () => {
  const apollo = org(8001, 'Apollo', { domain: 'apollo.io', domains: ['apollo.io'] });
  const written = { name: 'Apollo', domain: 'apollo.com' };

  it('with FUZZY Name it goes to the judge, not exact', async () => {
    const { operations } = over({ orgs: [apollo] });
    const result = await ask(operations, { decoded: ORG, record: written, constraints: fuzzy('Name') });
    expect(result.candidates.map((c) => [c.externalId, c.exact])).toEqual([['8001', false]]);
  });

  it('without FUZZY there is no candidate: the write creates', async () => {
    const { operations } = over({ orgs: [apollo] });
    const result = await ask(operations, { decoded: ORG, record: written, constraints: { any: [{ all: [{ field: 'Name' }] }] } });
    expect(result.candidates).toEqual([]);
  });

  it('a name hit that does not contradict is exact, and the contradicting one is left out', async () => {
    const bare = org(8002, 'Apollo');
    const { operations } = over({ orgs: [apollo, bare] });
    const result = await ask(operations, { decoded: ORG, record: written, constraints: fuzzy('Name') });
    expect(result.candidates.map((c) => [c.externalId, c.exact])).toEqual([['8002', true]]);
  });
});

describe('a contradicting exact name hit is never cut from the judge\'s candidates', () => {
  const apollo = org(8001, 'Apollo', { domain: 'apollo.io', domains: ['apollo.io'] });
  const written = { name: 'Apollo', domain: 'apollo.com' };
  const nearNames = Array.from({ length: 11 }, (_, i) => org(8100 + i, `Apollo ${i}`));

  it('eleven near names ahead of it: it is first, and the list stays at the bound', async () => {
    const { operations } = over({ orgs: [...nearNames, apollo] });
    const result = await ask(operations, { decoded: ORG, record: written, constraints: fuzzy('Name') });
    expect(result.candidates).toHaveLength(10);
    expect(result.candidates[0]).toMatchObject({ externalId: '8001', exact: false });
    expect(result.candidates.slice(1).map((c) => c.externalId)).toEqual(nearNames.slice(0, 9).map((o) => String(o.id)));
  });

  it('several hits come first, in Affinity\'s order, ahead of the near names', async () => {
    const second = org(8002, 'Apollo', { domain: 'apollo.net', domains: ['apollo.net'] });
    const { operations } = over({ orgs: [...nearNames, second, apollo] });
    const result = await ask(operations, { decoded: ORG, record: written, constraints: fuzzy('Name') });
    expect(result.candidates.slice(0, 2).map((c) => c.externalId)).toEqual(['8002', '8001']);
  });

  it('eleven contradicting hits with a bound of ten: refused by name, never cut', async () => {
    const same = Array.from({ length: 11 }, (_, i) => org(8200 + i, 'Apollo', { domain: `apollo${i}.io`, domains: [`apollo${i}.io`] }));
    const { operations } = over({ orgs: same });
    const failure = await ask(operations, { decoded: ORG, record: written, constraints: fuzzy('Name') }).catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(AffinityAmbiguousMatch);
    expect((failure as Error).message).toContain('11 organisations in Affinity are named "Apollo" and hold other domains than the written one');
    expect((failure as Error).message).toContain('judge takes at most 10 candidates');
  });

  it('a name written with doubled spaces finds the record in the near search too', async () => {
    const inc = org(8300, 'Apollo Inc', { domain: 'apollo.io', domains: ['apollo.io'] });
    const { operations, findManyOrganisations } = over({ orgs: [inc] });
    const result = await ask(operations, { decoded: ORG, record: { name: ' Apollo  Inc ', domain: 'apollo.com' }, constraints: fuzzy('Name') });
    expect(result.candidates.map((c) => [c.externalId, c.exact])).toEqual([['8300', false]]);
    expect(findManyOrganisations.mock.calls.map(([q]) => q.search)).toEqual(['apollo.com', 'Apollo Inc', 'Apollo Inc']);
  });
});

describe('a key Affinity cannot search', () => {
  it('unique by (Website) fails by name before any request', async () => {
    const { operations, findManyOrganisations } = over({});
    const failure = await ask(operations, { decoded: ORG, record: { name: 'Veltha' }, constraints: { any: [{ all: [{ field: 'Website' }] }] } }).catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(AffinityUnsearchableKey);
    expect((failure as Error).message).toBe(
      `AffinityAdapter: Affinity finds an organization by Domain and Name, and a person by Email, First name and Last name; 'unique by' names "Website", which Affinity cannot search. Drop it from 'unique by'.`,
    );
    expect(findManyOrganisations).not.toHaveBeenCalled();
  });

  it('a person key on an organisation is refused too', async () => {
    const { operations } = over({});
    await expect(ask(operations, { decoded: ORG, record: { name: 'Veltha' }, constraints: { any: [{ all: [{ field: 'Email' }] }] } })).rejects.toBeInstanceOf(AffinityUnsearchableKey);
  });
});

describe('judgeCandidatesFrom', () => {
  it('answers 10 when unset', () => expect(judgeCandidatesFrom({})).toBe(10));
  it('reads a whole number', () => expect(judgeCandidatesFrom({ judge_candidates: '25' })).toBe(25));
  it.each(['0', '-1', '2.5', 'ten', ''])('refuses %j by name', (raw) => {
    expect(() => judgeCandidatesFrom({ judge_candidates: raw })).toThrow(
      `@lf/affinity: the setting judge_candidates must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`,
    );
  });
});

describe('a search that fails fails the write', () => {
  const failing = () => {
    const refusal = new Error('Affinity Error: 503 (Service Unavailable)');
    const client = {
      findManyOrganisations: jest.fn(async () => { throw refusal; }),
      findManyPeople: jest.fn(async () => { throw refusal; }),
    } as unknown as AffinityAPIClient;
    return { operations: new AffinityOperations(client), refusal };
  };

  it('an organisation search answered with a server error is not "no candidates"', async () => {
    const { operations, refusal } = failing();
    await expect(ask(operations, { decoded: ORG, record: { name: 'Veltha' }, constraints: fuzzy('Name') })).rejects.toBe(refusal);
  });

  it('nor is a person search', async () => {
    const { operations, refusal } = failing();
    await expect(ask(operations, { decoded: PERSON, record: { firstName: 'Ada', lastName: 'Velt' }, constraints: fuzzy('First name') })).rejects.toBe(refusal);
  });
});
