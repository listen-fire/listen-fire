// `matchOrganisation` is an organisation write's identity search. A rule
// decides when it can: a domain Affinity holds, then an exact workspace name.
// When no rule decides, it answers every organisation the name search found
// and chooses none; the engine's judge chooses. It asks by DOMAIN first,
// through Affinity's `term` search — a substring match against the domain
// string Affinity stored.
//
// Affinity stores a bare host (`veltha.ai`). Searching by a URL origin
// (`https://veltha.ai`) is a substring match that can never hit, so every
// lookup for a URL-shaped domain fell through to the name search and, when the
// name had drifted at all, created a duplicate company.

import type { AffinityAPIClient } from '../api_client';

import { matchOrganisation } from '../common';

type Org = { id: number; name: string; domain: string; domains: string[]; global: boolean };

const VELTHA: Org = { id: 1, name: 'Veltha', domain: 'veltha.ai', domains: ['veltha.ai'], global: false };

function clientWith(orgs: Org[]) {
  const findManyOrganisations = jest.fn(async ({ search }: { search: string }) => {
    const term = search.toLowerCase();
    return orgs.filter(
      (o) => o.name.toLowerCase().includes(term) || o.domain.toLowerCase().includes(term),
    );
  });
  return { client: { findManyOrganisations } as unknown as AffinityAPIClient, findManyOrganisations };
}

describe('matchOrganisation searches by the domain Affinity actually stores', () => {
  it.each([
    ['a bare domain', 'veltha.ai'],
    ['a full URL', 'https://www.veltha.ai/careers?ref=x'],
    ['a bare host with www', 'www.veltha.ai'],
    ['a domain with stray padding', '  Veltha.ai  '],
  ])('searches by the bare host for %s', async (_label, input) => {
    const { client, findManyOrganisations } = clientWith([VELTHA]);

    const match = await matchOrganisation(client, { name: 'Veltha Labs', domain: input });

    expect(findManyOrganisations).toHaveBeenCalledWith(expect.objectContaining({ search: 'veltha.ai', includeGlobal: true }));
    expect(match).toEqual({ kind: 'decided', rule: 'domain', organisation: VELTHA });
  });

  it('still matches when Affinity stored the domain URL-shaped', async () => {
    // The comparison normalizes both sides, so which side carries the scheme
    // stops mattering.
    const stored = { ...VELTHA, domain: 'https://veltha.ai', domains: ['https://veltha.ai'] };
    const { client } = clientWith([stored]);

    expect(
      await matchOrganisation(client, { name: 'Veltha Labs', domain: 'veltha.ai' }),
    ).toEqual({ kind: 'decided', rule: 'domain', organisation: stored });
  });

  it('falls back to the name search when the domain is not one Affinity holds', async () => {
    const { client, findManyOrganisations } = clientWith([VELTHA]);

    const match = await matchOrganisation(client, { name: 'Veltha', domain: 'nowhere.example' });

    expect(match).toEqual({ kind: 'decided', rule: 'exact workspace name', organisation: VELTHA });
    expect(findManyOrganisations).toHaveBeenCalledWith(expect.objectContaining({ search: 'nowhere.example', includeGlobal: true }));
    expect(findManyOrganisations).toHaveBeenCalledWith(expect.objectContaining({ search: 'Veltha', includeGlobal: true }));
  });
});

// The miss behind this (Project A, 15 Sept): a deal "Fyvie" with no website,
// and Affinity's own global "Fyvie AI". The module no longer judges whether a
// near name is the same company: it answers every record the name search
// found, workspace and global, and the engine's judge chooses.
describe('matchOrganisation answers candidates when no rule decides', () => {
  const FYVIE_GLOBAL: Org = { id: 10, name: 'Fyvie AI', domain: 'fyvie.ai', domains: ['fyvie.ai'], global: true };
  const FYVIE_PRIVATE: Org = { id: 11, name: 'Fyvie', domain: '', domains: [], global: false };
  const FYVIE_EXACT_GLOBAL: Org = { id: 12, name: 'Fyvie', domain: 'fyvie.com', domains: ['fyvie.com'], global: true };
  const FYVIE_LABS: Org = { id: 13, name: 'Fyvie Labs', domain: 'fyvielabs.com', domains: [], global: false };

  it('(a) a domain hit is the answer, over every name candidate', async () => {
    const { client } = clientWith([FYVIE_PRIVATE, FYVIE_GLOBAL]);

    const match = await matchOrganisation(client, { name: 'Fyvie', domain: 'https://fyvie.ai' });

    expect(match).toEqual({ kind: 'decided', rule: 'domain', organisation: FYVIE_GLOBAL });
  });

  it('(b) an exact workspace name is the answer, over a global record with the same name', async () => {
    const { client } = clientWith([FYVIE_EXACT_GLOBAL, FYVIE_PRIVATE]);

    const match = await matchOrganisation(client, { name: 'Fyvie' });

    expect(match).toEqual({ kind: 'decided', rule: 'exact workspace name', organisation: FYVIE_PRIVATE });
  });

  it('(c) several near names: every one, workspace and global, and no choice made', async () => {
    const { client, findManyOrganisations } = clientWith([FYVIE_LABS, FYVIE_GLOBAL, FYVIE_EXACT_GLOBAL]);

    const match = await matchOrganisation(client, { name: 'Fyvie' });

    expect(findManyOrganisations).toHaveBeenCalledTimes(1);
    expect(findManyOrganisations).toHaveBeenCalledWith(expect.objectContaining({ search: 'Fyvie', includeGlobal: true }));
    expect(match).toEqual({ kind: 'candidates', organisations: [FYVIE_LABS, FYVIE_GLOBAL, FYVIE_EXACT_GLOBAL] });
  });

  it('a global record with the exact name is a candidate, not an answer', async () => {
    const { client } = clientWith([FYVIE_EXACT_GLOBAL]);

    expect(await matchOrganisation(client, { name: 'Fyvie' })).toEqual({ kind: 'candidates', organisations: [FYVIE_EXACT_GLOBAL] });
  });

  it('(d) nothing found: no candidates', async () => {
    const { client } = clientWith([]);

    expect(await matchOrganisation(client, { name: 'Fyvie' })).toEqual({ kind: 'candidates', organisations: [] });
  });

  it('a write with a domain and no name does not search by an empty name', async () => {
    const { client, findManyOrganisations } = clientWith([VELTHA]);

    expect(await matchOrganisation(client, { name: '', domain: 'nowhere.example' })).toEqual({ kind: 'candidates', organisations: [] });
    expect(findManyOrganisations).toHaveBeenCalledTimes(1);
  });
});
