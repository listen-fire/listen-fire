// `findMatchingOrganisation` is an organisation write's identity search. The
// module's rules decide: a domain the organisation holds, then an exact
// workspace name. Nothing else finds a record, and the write creates. It asks
// by DOMAIN first,
// through Affinity's `term` search — a substring match against the domain
// string Affinity stored.
//
// Affinity stores a bare host (`veltha.ai`). Searching by a URL origin
// (`https://veltha.ai`) is a substring match that can never hit, so every
// lookup for a URL-shaped domain fell through to the name search and, when the
// name had drifted at all, created a duplicate company.

import type { AffinityAPIClient } from '../api_client';

import { findMatchingOrganisation } from '../common';

type Org = { id: number; name: string; domain: string; domains: string[]; global: boolean };

const VELTHA: Org = { id: 1, name: 'Veltha', domain: 'veltha.ai', domains: ['veltha.ai'], global: false };

function clientWith(orgs: Org[]) {
  const findManyOrganisations = jest.fn(async ({ search }: { search: string }) => {
    const term = search.toLowerCase();
    return orgs.filter(
      (o) => o.name.toLowerCase().includes(term) || o.domains.some((d) => d.toLowerCase().includes(term)),
    );
  });
  return { client: { findManyOrganisations } as unknown as AffinityAPIClient, findManyOrganisations };
}

describe('findMatchingOrganisation searches by the domain Affinity actually stores', () => {
  it.each([
    ['a bare domain', 'veltha.ai'],
    ['a full URL', 'https://www.veltha.ai/careers?ref=x'],
    ['a bare host with www', 'www.veltha.ai'],
    ['a host with a trailing slash', 'veltha.ai/'],
    ['a domain with stray padding and capitals', '  Veltha.ai  '],
  ])('finds the organisation by its domain for %s', async (_label, input) => {
    const { client, findManyOrganisations } = clientWith([VELTHA]);

    const match = await findMatchingOrganisation(client, { name: 'Veltha Labs', domain: input });

    expect(findManyOrganisations).toHaveBeenCalledWith(expect.objectContaining({ search: 'veltha.ai', includeGlobal: true }));
    expect(match).toEqual(VELTHA);
  });

  it('finds the organisation by a secondary domain it holds', async () => {
    const twoDomains = { ...VELTHA, domains: ['veltha.ai', 'veltha.io'] };
    const { client } = clientWith([twoDomains]);

    expect(await findMatchingOrganisation(client, { name: 'Veltha Labs', domain: 'https://www.veltha.io' })).toEqual(twoDomains);
  });

  it('still matches when Affinity stored the domain URL-shaped', async () => {
    // The comparison normalizes both sides, so which side carries the scheme
    // stops mattering.
    const stored = { ...VELTHA, domain: 'https://veltha.ai', domains: ['https://veltha.ai'] };
    const { client } = clientWith([stored]);

    expect(await findMatchingOrganisation(client, { name: 'Veltha Labs', domain: 'veltha.ai' })).toEqual(stored);
  });

  it('falls back to the name search when the domain is not one Affinity holds, and a named company holding another domain is not taken', async () => {
    const { client, findManyOrganisations } = clientWith([VELTHA]);

    const match = await findMatchingOrganisation(client, { name: 'Veltha', domain: 'nowhere.example' });

    expect(match).toBeNull();
    expect(findManyOrganisations).toHaveBeenCalledWith(expect.objectContaining({ search: 'nowhere.example', includeGlobal: true }));
    expect(findManyOrganisations).toHaveBeenCalledWith(expect.objectContaining({ search: 'Veltha', includeGlobal: true }));
  });
});

// The miss behind the old judge (Project A, 15 Sept): a deal "Fyvie" with no
// website, and Affinity's own global "Fyvie AI". The module no longer judges
// whether a near name is the same company: a near name finds nothing, and
// the write creates.
describe('findMatchingOrganisation finds a record only by its rules', () => {
  const FYVIE_GLOBAL: Org = { id: 10, name: 'Fyvie AI', domain: 'fyvie.ai', domains: ['fyvie.ai'], global: true };
  const FYVIE_PRIVATE: Org = { id: 11, name: 'Fyvie', domain: '', domains: [], global: false };
  const FYVIE_EXACT_GLOBAL: Org = { id: 12, name: 'Fyvie', domain: 'fyvie.com', domains: ['fyvie.com'], global: true };
  const FYVIE_LABS: Org = { id: 13, name: 'Fyvie Labs', domain: 'fyvielabs.com', domains: [], global: false };
  const FYVIE_TWIN: Org = { id: 14, name: 'FYVIE', domain: '', domains: [], global: false };

  it('a domain hit is the answer, over every name', async () => {
    const { client } = clientWith([FYVIE_PRIVATE, FYVIE_GLOBAL]);

    expect(await findMatchingOrganisation(client, { name: 'Fyvie', domain: 'https://fyvie.ai' })).toEqual(FYVIE_GLOBAL);
  });

  it('an exact workspace name, case ignored, is the answer, over a global record with the same name', async () => {
    const { client } = clientWith([FYVIE_EXACT_GLOBAL, FYVIE_PRIVATE]);

    expect(await findMatchingOrganisation(client, { name: 'fyvie' })).toEqual(FYVIE_PRIVATE);
  });

  it('a global record that matches only by name is not taken', async () => {
    const { client } = clientWith([FYVIE_EXACT_GLOBAL]);

    expect(await findMatchingOrganisation(client, { name: 'Fyvie' })).toBeNull();
  });

  it('near names find nothing, one or many', async () => {
    expect(await findMatchingOrganisation(clientWith([FYVIE_LABS]).client, { name: 'Fyvie' })).toBeNull();
    const { client, findManyOrganisations } = clientWith([FYVIE_LABS, FYVIE_GLOBAL]);
    expect(await findMatchingOrganisation(client, { name: 'Fyvie' })).toBeNull();
    expect(findManyOrganisations).toHaveBeenCalledTimes(1);
  });

  // The search's order is not documented: taking the first of two would let
  // two runs change two different companies.
  it('two workspace records with the same exact name, case ignored: refused, saying how many and to write the domain', async () => {
    const { client } = clientWith([FYVIE_GLOBAL, FYVIE_PRIVATE, FYVIE_TWIN]);

    await expect(findMatchingOrganisation(client, { name: 'Fyvie' })).rejects.toThrow(
      '2 organisations in Affinity are named "Fyvie", so the write cannot tell which one to change. ' +
        'Write the Domain of the one you mean, and the write finds it by its domain. ' +
        'They are: id 11 "Fyvie"; id 14 "FYVIE".',
    );
  });

  it('two records with the same exact name: a domain one of them holds decides', async () => {
    const held = { ...FYVIE_TWIN, domain: 'fyvie.io', domains: ['fyvie.io'] };
    const { client } = clientWith([FYVIE_PRIVATE, held]);

    expect(await findMatchingOrganisation(client, { name: 'Fyvie', domain: 'https://fyvie.io' })).toEqual(held);
  });

  it('nothing found: nothing', async () => {
    expect(await findMatchingOrganisation(clientWith([]).client, { name: 'Fyvie' })).toBeNull();
  });

  it('two same named records holding no domain and a written domain: refused, saying none holds the written domain', async () => {
    const A: Org = { id: 30, name: 'Fyvie', domain: '', domains: [], global: false };
    const B: Org = { id: 31, name: 'Fyvie', domain: '', domains: [], global: false };
    const { client } = clientWith([A, B]);

    await expect(findMatchingOrganisation(client, { name: 'Fyvie', domain: 'fyvie.example' })).rejects.toThrow(
      '2 organisations in Affinity are named "Fyvie" and none holds the written domain; write a domain one of them holds. ' +
        'They are: id 30 "Fyvie"; id 31 "Fyvie".',
    );
  });

  it('a write with a domain and no name does not search by an empty name', async () => {
    const { client, findManyOrganisations } = clientWith([VELTHA]);

    expect(await findMatchingOrganisation(client, { name: '', domain: 'nowhere.example' })).toBeNull();
    expect(findManyOrganisations).toHaveBeenCalledTimes(1);
  });
});

// A written host finds the company holding that host, or the company holding
// its registrable parent; never a company holding a sibling host on the same
// parent. The public suffix list's private section is on, so a site on a
// shared host such as `github.io` is its own registrable domain.
describe('findMatchingOrganisation by a host', () => {
  const ACME: Org = { id: 20, name: 'Acme', domain: 'acme.com', domains: ['acme.com'], global: false };
  const OTHER_SUBSTACK: Org = { id: 21, name: 'Other', domain: 'other.substack.com', domains: ['other.substack.com'], global: false };
  const Y_PAGES: Org = { id: 22, name: 'Y Pages', domain: 'y.github.io', domains: ['y.github.io'], global: false };

  it.each(['www.acme.com', 'app.acme.com', 'https://app.acme.com/login'])('%s finds the company holding acme.com', async (written) => {
    const { client } = clientWith([ACME]);

    expect(await findMatchingOrganisation(client, { name: 'Acme Labs', domain: written })).toEqual(ACME);
  });

  // Affinity's search could answer any record; the rule, not the search,
  // keeps a sibling out.
  const answeringAll = (orgs: Org[]) =>
    ({ findManyOrganisations: jest.fn(async () => orgs) }) as unknown as AffinityAPIClient;

  it('acme.substack.com does not find the company holding other.substack.com', async () => {
    const client = answeringAll([OTHER_SUBSTACK]);

    expect(await findMatchingOrganisation(client, { name: 'Acme', domain: 'acme.substack.com' })).toBeNull();
  });

  it('x.github.io does not find the company holding y.github.io', async () => {
    const client = answeringAll([Y_PAGES]);

    expect(await findMatchingOrganisation(client, { name: 'X Pages', domain: 'x.github.io' })).toBeNull();
  });

  it('x.github.io does not find the company holding github.io', async () => {
    const GITHUB: Org = { id: 24, name: 'GitHub Pages Host', domain: 'github.io', domains: ['github.io'], global: false };
    const client = answeringAll([GITHUB]);

    expect(await findMatchingOrganisation(client, { name: 'X Pages', domain: 'x.github.io' })).toBeNull();
  });

  it('x.github.io finds the company holding x.github.io', async () => {
    const X_PAGES: Org = { id: 25, name: 'X Site', domain: 'x.github.io', domains: ['x.github.io'], global: false };
    const client = answeringAll([Y_PAGES, X_PAGES]);

    expect(await findMatchingOrganisation(client, { name: 'Unrelated', domain: 'x.github.io' })).toEqual(X_PAGES);
  });

  it('the written host itself is preferred over its parent', async () => {
    const app: Org = { id: 23, name: 'Acme App', domain: 'app.acme.com', domains: ['app.acme.com'], global: false };
    const { client } = clientWith([ACME, app]);

    expect(await findMatchingOrganisation(client, { name: 'Acme', domain: 'app.acme.com' })).toEqual(app);
  });
});

// A name hit whose domain contradicts the written one is not exact (ruled
// 2026-12-20): "Apollo" written with apollo.com is not the "Apollo" Affinity
// holds with apollo.io. The domain is compared the way the domain rule does.
describe('findMatchingOrganisation by a name whose domain differs', () => {
  const APOLLO_IO: Org = { id: 40, name: 'Apollo', domain: 'apollo.io', domains: ['apollo.io'], global: false };

  it('a written domain the named company does not hold is not an exact hit', async () => {
    expect(await findMatchingOrganisation(clientWith([APOLLO_IO]).client, { name: 'Apollo', domain: 'apollo.com' })).toBeNull();
  });

  it('no written domain: the exact name adopts', async () => {
    expect(await findMatchingOrganisation(clientWith([APOLLO_IO]).client, { name: 'Apollo' })).toEqual(APOLLO_IO);
  });

  it('a named company holding no domain adopts, whatever domain is written', async () => {
    const bare: Org = { ...APOLLO_IO, domain: '', domains: [] };
    expect(await findMatchingOrganisation(clientWith([bare]).client, { name: 'Apollo', domain: 'apollo.com' })).toEqual(bare);
  });

  // Affinity's domain search is by its own index and can miss a record that
  // holds the domain; the name path must then decide on its own.
  const missingByDomain = (orgs: Org[]) =>
    ({ findManyOrganisations: jest.fn(async ({ search }: { search: string }) => orgs.filter((o) => o.name.toLowerCase().includes(search.toLowerCase()))) }) as unknown as AffinityAPIClient;

  it('a www difference is the same domain', async () => {
    const withWww: Org = { ...APOLLO_IO, domain: 'www.apollo.com', domains: ['www.apollo.com'] };
    expect(await findMatchingOrganisation(missingByDomain([withWww]), { name: 'Apollo', domain: 'apollo.com' })).toEqual(withWww);
  });

  it('a company holding the written domain as a secondary domain is not contradicted', async () => {
    const both: Org = { ...APOLLO_IO, domains: ['apollo.io', 'apollo.com'] };
    expect(await findMatchingOrganisation(missingByDomain([both]), { name: 'Apollo', domain: 'apollo.com' })).toEqual(both);
  });

  it('a record whose only domain texts cannot be parsed has no usable domain: the name adopts', async () => {
    const unparsable: Org = { ...APOLLO_IO, domain: ' ', domains: ['  ', ':::'] };
    expect(await findMatchingOrganisation(missingByDomain([unparsable]), { name: 'Apollo', domain: 'apollo.com' })).toEqual(unparsable);
  });

  it('a record with one parsable domain that differs and one that cannot be parsed contradicts', async () => {
    const mixed: Org = { ...APOLLO_IO, domain: ' ', domains: ['  ', 'apollo.io'] };
    expect(await findMatchingOrganisation(missingByDomain([mixed]), { name: 'Apollo', domain: 'apollo.com' })).toBeNull();
  });

  it('two name hits, one contradicting: the other is adopted, with no tie refusal', async () => {
    const bare: Org = { id: 41, name: 'Apollo', domain: '', domains: [], global: false };
    expect(await findMatchingOrganisation(clientWith([APOLLO_IO, bare]).client, { name: 'Apollo', domain: 'apollo.com' })).toEqual(bare);
  });

  it('two name hits, both contradicting: none is adopted, and they do not tie', async () => {
    const other: Org = { id: 42, name: 'Apollo', domain: 'apollo.net', domains: ['apollo.net'], global: false };
    expect(await findMatchingOrganisation(clientWith([APOLLO_IO, other]).client, { name: 'Apollo', domain: 'apollo.com' })).toBeNull();
  });
});
