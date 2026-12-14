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

  it('falls back to the name search when the domain is not one Affinity holds', async () => {
    const { client, findManyOrganisations } = clientWith([VELTHA]);

    const match = await findMatchingOrganisation(client, { name: 'Veltha', domain: 'nowhere.example' });

    expect(match).toEqual(VELTHA);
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

  // As before 0.18: the exact name rule ran before any model, and took the
  // first workspace record of that name the search answered.
  it('several workspace records with the same exact name: the first the search answers', async () => {
    const { client } = clientWith([FYVIE_GLOBAL, FYVIE_PRIVATE, FYVIE_TWIN]);

    expect(await findMatchingOrganisation(client, { name: 'Fyvie' })).toEqual(FYVIE_PRIVATE);
  });

  it('nothing found: nothing', async () => {
    expect(await findMatchingOrganisation(clientWith([]).client, { name: 'Fyvie' })).toBeNull();
  });

  it('a write with a domain and no name does not search by an empty name', async () => {
    const { client, findManyOrganisations } = clientWith([VELTHA]);

    expect(await findMatchingOrganisation(client, { name: '', domain: 'nowhere.example' })).toBeNull();
    expect(findManyOrganisations).toHaveBeenCalledTimes(1);
  });
});
