// Dealroom adapter + PollSource — the entry surface, every describe, the edge
// walks, the WHERE/ORDER BY pushdown and the poll's checkpoint behaviour.
// No network: the API client is faked.

import type { Expression } from 'engine-contracts/expression/expression';

import {
  ADAPTER_META_TYPE_ID,
  makeMetaPosition,
  makeStablePosition,
  positionRecordId,
} from 'movement-engine/public/catalog';
import {
  DEALROOM_MAX_OFFSET,
  DealroomOffsetCapError,
  parseDealroomInstant,
  type DealroomApiClient,
  type DealroomCompany,
  type DealroomFund,
  type DealroomFundingRound,
  type DealroomInvestor,
  type DealroomPage,
  type DealroomPerson,
  type DealroomSearchRequest,
  type DealroomTeamMember,
} from '../api_client';
import { DealroomAdapter, DEALROOM_MANIFEST } from '../index';
import { pollDealroom } from '../poll';
import {
  companySearchFromWhere,
  fundingRoundSearchFromWhere,
  investorSearchFromWhere,
  personSearchFromWhere,
  sortFromOrderBy,
  teamRequestFromWhere,
} from '../filter';
import {
  DEALROOM_COMPANY_TYPE_ID,
  DEALROOM_DATABASE_TYPE_ID,
  DEALROOM_FUNDING_ROUND_TYPE_ID,
  DEALROOM_FUND_TYPE_ID,
  DEALROOM_INVESTOR_TYPE_ID,
  DEALROOM_PERSON_TYPE_ID,
  DEALROOM_ROUND_INVESTOR_TYPE_ID,
  DEALROOM_TEAM_MEMBER_TYPE_ID,
  decodePairId,
  encodePairId,
} from '../types';


const CREATED_UTC = '2026-09-10 08:00:00';
const CREATED_MS = Date.UTC(2026, 8, 10, 8, 0, 0);

// ── fixtures ────────────────────────────────────────────────────────────────

function company(over: Partial<DealroomCompany> = {}): DealroomCompany {
  return {
    id: 101,
    name: 'Acme',
    path: 'acme',
    tagline: 'We make things',
    about: 'A longer write-up.',
    url: 'https://dealroom.co/companies/acme',
    website_url: 'acme.com',
    linkedin_url: 'https://linkedin.com/company/acme',
    twitter_url: null,
    images: { '32x32': null, '74x74': null, '100x100': 'https://img.example/acme.png' },
    employees: '11-50',
    employees_latest: 42,
    growth_stage: 'early growth',
    company_status: 'operational',
    total_funding: 12_000_000,
    total_funding_currency: 'EUR',
    last_funding: 5_000_000,
    last_funding_date: '2026-05-01',
    launch_year: 2019,
    industries: [{ id: 1, name: 'fintech' }],
    sub_industries: ['payments'],
    technologies: ['ai'],
    tags: ['saas'],
    hq_locations: [
      { id: 9, is_headquarters: false, city: { name: 'Lyon' }, country: { name: 'France' } },
      { id: 7, is_headquarters: true, city: { name: 'Berlin' }, country: { name: 'Germany' } },
    ],
    job_openings: 3,
    patents_count: 1,
    has_strong_founder: true,
    has_super_founder: false,
    has_promising_founder: false,
    last_updated: null,
    last_updated_utc: '2026-09-12 10:30:00',
    created_utc: CREATED_UTC,
    ...over,
  };
}

function investor(over: Partial<DealroomInvestor> = {}): DealroomInvestor {
  return {
    id: 201,
    name: 'Index Ventures',
    path: 'index_ventures',
    investor_type: 'vc',
    tagline: null,
    about: null,
    url: 'https://dealroom.co/investors/index_ventures',
    website_url: 'indexventures.com',
    linkedin_url: null,
    images: { '100x100': 'https://img.example/index.png' },
    employees: '51-200',
    deal_size: '1m-10m',
    launch_year: 1996,
    total_funding: 0,
    recent_funding: 0,
    investments_num: 900,
    investment_stages: ['seed', 'series a'],
    industry_experience: [{ id: 1, name: 'fintech' }],
    location_experience: [{ id: 2, name: 'Europe' }],
    tags: [],
    hq_locations: [{ id: 3, is_headquarters: true, city: { name: 'London' }, country: { name: 'United Kingdom' } }],
    last_updated: null,
    last_updated_utc: '2026-09-11 09:00:00',
    created_utc: CREATED_UTC,
    ...over,
  };
}

function person(over: Partial<DealroomPerson> = {}): DealroomPerson {
  return {
    id: 301,
    name: 'Ada Byron',
    path: 'ada_byron',
    tagline: 'Founder at Acme',
    url: 'https://dealroom.co/founders/ada_byron',
    website_url: null,
    linkedin_url: 'https://linkedin.com/in/ada',
    twitter_url: null,
    images: { '100x100': 'https://img.example/ada.png' },
    gender: 'female',
    is_founder: true,
    is_serial_founder: true,
    is_strong_founder: true,
    is_super_founder: false,
    is_promising_founder: false,
    founder_score: 8,
    founded_companies_total_funding: 12_000_000,
    backgrounds: [{ id: 4, name: 'Big Tech' }],
    hq_locations: [{ id: 7, is_headquarters: true, city: { name: 'Berlin' }, country: { name: 'Germany' } }],
    last_updated: null,
    last_updated_utc: '2026-09-09 09:00:00',
    created_utc: CREATED_UTC,
    companies: { total: 1, items: [company({ id: 102, name: 'Difference Engine' })] },
    ...over,
  };
}

function round(over: Partial<DealroomFundingRound> = {}): DealroomFundingRound {
  return {
    id: 401,
    round: 'SERIES A',
    standardised_round_label: 'series a',
    year: 2026,
    month: 5,
    amount: 8_000_000,
    currency: 'EUR',
    amount_usd_million: 8.6,
    amount_eur_million: 8,
    valuation: 40_000_000,
    is_verified: true,
    is_undisclosed: false,
    news_source: 'https://news.example/acme',
    unknown_investors: ['A family office'],
    last_updated: null,
    last_updated_utc: '2026-09-10 08:00:00',
    created_utc: CREATED_UTC,
    company: company(),
    investors: [{ id: 201, name: 'Index Ventures', path: 'index_ventures', url: 'https://dealroom.co/investors/index_ventures', lead: true }],
    ...over,
  };
}

function teamMember(over: Partial<DealroomTeamMember> = {}): DealroomTeamMember {
  return {
    id: 301,
    name: 'Ada Byron',
    path: 'ada_byron',
    url: 'https://dealroom.co/founders/ada_byron',
    linkedin_url: 'https://linkedin.com/in/ada',
    titles: [{ id: 1, name: 'CEO' }, { id: 2, name: 'Co-founder' }],
    past: false,
    is_founder: true,
    is_executive: true,
    is_partner: false,
    year_start: 2019,
    year_end: null,
    ...over,
  };
}

function fund(over: Partial<DealroomFund> = {}): DealroomFund {
  return {
    id: 501,
    fund_name: 'Index Growth VI',
    fund_type: 'growth',
    amount: 900_000_000,
    currency: 'USD',
    is_closed: true,
    date: '2026-01-01',
    date_utc: '2026-01-01 00:00:00',
    ...over,
  };
}

const page = <T,>(items: T[]): DealroomPage<T> => ({ total: items.length, items });

/** A page-one-only fake: every listing answers with the rows it was given, so a
 *  short page ends the walk on the first request. */
function fakeClient(
  over: Partial<Record<keyof DealroomApiClient, unknown>> = {},
): DealroomApiClient {
  return {
    searchCompanies: async () => page([company()]),
    searchInvestors: async () => page([investor()]),
    searchPeople: async () => page([person()]),
    searchFundingRounds: async () => page([round()]),
    getCompany: async () => company(),
    getInvestor: async () => investor(),
    getPerson: async () => person(),
    listCompanyFundingRounds: async () => page([round()]),
    listCompanyInvestors: async () => page([investor()]),
    listCompanyTeam: async () => page([teamMember()]),
    listSimilarCompanies: async () => page([company({ id: 103, name: 'Beta' })]),
    listInvestorInvestments: async () => page([company()]),
    listInvestorFundingRounds: async () => page([round()]),
    listInvestorCoInvestors: async () => page([investor({ id: 202, name: 'Accel' })]),
    listInvestorFunds: async () => page([fund()]),
    listInvestorTeam: async () => page([teamMember()]),
    ...over,
  } as unknown as DealroomApiClient;
}

const adapterWith = (client: DealroomApiClient) => new DealroomAdapter(async () => client);

/** An adapter that never reaches Dealroom: the reads it is asked for are static. */
const offline = () =>
  new DealroomAdapter(async () => {
    throw new Error('this test reaches no Dealroom');
  });

// The engine's source-read wrapper restamps a position's recordType to the
// NATURAL type name before a field/edge read. Mirror that here.
const at = (recordType: string, recordId: string, data: unknown) =>
  makeStablePosition({ adapterType: 'dealroom', recordType, recordId, data });

// WHERE-expression builders, in the shape the engine pushes.
const prop = (name: string): Expression => ({ type: 'property', propertyTypeId: name }) as Expression;
const value = (v: string | number | boolean | null): Expression =>
  ({ type: 'static', value: v }) as Expression;
const list = (...vs: Array<string | number>): Expression =>
  ({ type: 'list', elements: vs.map(value) }) as Expression;
const cmp = (
  left: Expression,
  op: 'eq' | 'in' | 'contains' | 'gt' | 'gte' | 'lt' | 'lte',
  right: Expression,
): Expression => ({ type: 'compare', op, left, right }) as Expression;
const and = (...operands: Expression[]): Expression =>
  ({ type: 'logical', op: 'and', operands }) as Expression;

// ── entry surface ───────────────────────────────────────────────────────────

describe('DealroomAdapter entry surface', () => {
  const adapter = offline();

  it('publishes one entry per type, with a root collection only where the root can enumerate', async () => {
    const entries = await adapter.listEntryPoints();
    expect(
      entries.map((e) => ({
        typeId: e.typeId,
        readable: e.readable,
        writable: e.writable,
        listenable: e.listenable ?? false,
        collection: e.collectionName ?? null,
      })),
    ).toEqual([
      { typeId: DEALROOM_COMPANY_TYPE_ID, readable: true, writable: false, listenable: false, collection: 'Companies' },
      { typeId: DEALROOM_INVESTOR_TYPE_ID, readable: true, writable: false, listenable: false, collection: 'Investors' },
      { typeId: DEALROOM_PERSON_TYPE_ID, readable: true, writable: false, listenable: false, collection: 'People' },
      { typeId: DEALROOM_FUNDING_ROUND_TYPE_ID, readable: true, writable: false, listenable: true, collection: 'Funding Rounds' },
      { typeId: DEALROOM_TEAM_MEMBER_TYPE_ID, readable: false, writable: false, listenable: false, collection: null },
      { typeId: DEALROOM_ROUND_INVESTOR_TYPE_ID, readable: false, writable: false, listenable: false, collection: null },
      { typeId: DEALROOM_FUND_TYPE_ID, readable: false, writable: false, listenable: false, collection: null },
    ]);
  });

  it('declares Funding Rounds as a polled, cursored edge and nothing else as listenable', async () => {
    const entries = await adapter.listEntryPoints();
    expect(entries.filter((e) => e.listenable).map((e) => ({
      collection: e.collectionName,
      delivery: e.delivery,
      pollEverySeconds: e.pollEverySeconds,
      cursor: e.cursor,
      filter: e.capability?.filter,
    }))).toEqual([{ collection: 'Funding Rounds', delivery: 'polled', pollEverySeconds: 600, cursor: true, filter: 'native' }]);
  });

  it('declares the poll trigger, the Dealroom credential and how a 0.12 listen becomes a traversal', () => {
    expect(DEALROOM_MANIFEST.supportedTriggers).toEqual(['poll']);
    expect(DEALROOM_MANIFEST.requiredCredentialType).toBe('DEALROOM');
    expect(DEALROOM_MANIFEST.triggerKinds).toEqual(['DEALROOM']);
    expect(DEALROOM_MANIFEST).not.toHaveProperty('subscribableEvents');
    expect(DEALROOM_MANIFEST).not.toHaveProperty('defaultSubscribedEvents');
    expect(DEALROOM_MANIFEST).not.toHaveProperty('listenConfig');
    const rounds = {
      path: ['Funding Rounds'],
      aliases: ['r'],
      paramFrom: 'Funding Round',
      keys: {
        rounds: { hop: 0, field: 'Round', op: 'in' },
        industries: { hop: 0, field: 'Company Industries', op: 'contains' },
        hq_locations: { hop: 0, field: 'Company Locations', op: 'contains' },
      },
    };
    // 0.12's one event, named or not, is the same listen.
    expect(DEALROOM_MANIFEST.listenSettingsBecome).toEqual({ ...rounds, byEvent: { funding_round: rounds } });
    // Dealroom has no record-writing endpoint at all.
    expect(DEALROOM_MANIFEST.methods).not.toEqual(expect.arrayContaining(['createRecord']));
  });
});

// ── describe ────────────────────────────────────────────────────────────────

describe('DealroomAdapter.describe', () => {
  const adapter = offline();

  it('describes the database meta node with the four root collections, Funding Rounds listenable', async () => {
    for (const ref of [ADAPTER_META_TYPE_ID, DEALROOM_DATABASE_TYPE_ID]) {
      const d = await adapter.describe(ref);
      expect(d?.typeId).toBe(DEALROOM_DATABASE_TYPE_ID);
      expect(d?.references.map((r) => r.name)).toEqual([
        'Companies', 'Investors', 'People', 'Funding Rounds',
      ]);
      expect(d?.references.filter((r) => r.listenable).map((r) => r.name)).toEqual(['Funding Rounds']);
      // Nothing on Dealroom is writable.
      expect(d?.references.filter((r) => r.writable)).toEqual([]);
      // Every root collection pushes filter, order AND limit; the three
      // searches paged through the engine declare the order they page in.
      for (const collection of ['Companies', 'Investors', 'People', 'Funding Rounds']) {
        expect(d?.references.find((r) => r.name === collection)?.capability).toEqual({
          filter: 'native',
          order: 'native',
          supportsLimit: true,
          ...(collection === 'Funding Rounds' ? {} : { naturalOrder: { field: 'Created At', direction: 'desc' } }),
        });
      }
    }
  });

  it('describes a company, its pushable fields and its four edges', async () => {
    const d = await adapter.describe('Company');
    expect(d?.typeId).toBe(DEALROOM_COMPANY_TYPE_ID);
    expect(d?.fields.every((f) => f.writable === false)).toBe(true);
    expect(d?.fields.map((f) => f.displayName)).toEqual([
      'Name', 'Path', 'Tagline', 'About', 'Website', 'Website URL', 'LinkedIn URL',
      'Twitter URL',
      'Dealroom URL', 'Logo URL', 'Employees', 'Employees Latest', 'Growth Stage',
      'Company Status', 'Total Funding', 'Total Funding Currency', 'Last Funding',
      'Last Funding Date', 'Launch Year', 'Industries', 'Sub Industries', 'Technologies',
      'Tags', 'HQ City', 'HQ Country', 'Job Openings', 'Patents Count',
      'Has Strong Founder', 'Has Super Founder', 'Has Promising Founder',
      'Last Updated', 'Created At',
    ]);
    expect(d?.fields.find((f) => f.displayName === 'Name')?.capability).toEqual({
      filterOperators: ['eq', 'contains'],
      orderable: true,
    });
    // The domain pushes; the full URL is the engine's to satisfy, so an author
    // who filters on it is never told a search happened that did not.
    expect(d?.fields.find((f) => f.displayName === 'Website')?.capability).toEqual({
      filterOperators: ['eq', 'contains'],
    });
    expect(d?.fields.find((f) => f.displayName === 'Website URL')?.capability).toBeUndefined();
    expect(d?.references.map((r) => r.name)).toEqual([
      'Funding Rounds', 'Investors', 'Team', 'Similar Companies',
    ]);
  });

  it('describes an investor, a person and a funding round', async () => {
    const investorType = await adapter.describe('Investor');
    expect(investorType?.references.map((r) => r.name)).toEqual([
      'Investments', 'Funding Rounds', 'Co-Investors', 'Funds', 'Team',
    ]);

    const personType = await adapter.describe('Person');
    expect(personType?.references.map((r) => r.name)).toEqual(['Companies']);
    expect(personType?.fields.map((f) => f.displayName)).toEqual(
      expect.arrayContaining(['Founder Score', 'Backgrounds', 'HQ City', 'HQ Country']),
    );

    const roundType = await adapter.describe('Funding Round');
    expect(roundType?.references.map((r) => ({ name: r.name, cardinality: r.cardinality }))).toEqual([
      { name: 'Company', cardinality: 'one' },
      { name: 'Investors', cardinality: 'many' },
    ]);
  });

  it('describes the pair nodes and the fund', async () => {
    const member = await adapter.describe('Team Member');
    expect(member?.fields.map((f) => f.displayName)).toEqual([
      'Titles', 'Is Founder', 'Is Executive', 'Is Partner', 'Past', 'Start Year',
      'End Year', 'Name', 'LinkedIn URL', 'Dealroom URL',
    ]);
    expect(member?.references.map((r) => r.name)).toEqual(['Person']);

    const participation = await adapter.describe('Round Investor');
    expect(participation?.fields.map((f) => f.displayName)).toEqual(['Name', 'Lead', 'Dealroom URL']);
    expect(participation?.references.map((r) => r.name)).toEqual(['Investor']);

    const fundType = await adapter.describe('Fund');
    expect(fundType?.fields.map((f) => f.displayName)).toEqual([
      'Name', 'Fund Type', 'Amount', 'Currency', 'Is Closed', 'Date',
    ]);
    expect(fundType?.references).toEqual([]);
  });

  it('answers null for a type it does not own', async () => {
    expect(await adapter.describe('Nonexistent')).toBeNull();
  });

  it('walks from the root to a company and on to its team', async () => {
    const root = await adapter.edgesFrom(makeMetaPosition('dealroom'));
    expect(root?.targetNodes?.['Companies']?.displayName).toBe('Company');
    const hop = await adapter.edgesFrom(at('Company', '101', company()));
    expect(hop?.descriptor.typeId).toBe(DEALROOM_COMPANY_TYPE_ID);
    expect(hop?.targetNodes?.['company_team']?.displayName).toBe('Team Member');
  });
});

// ── field reads ─────────────────────────────────────────────────────────────

describe('DealroomAdapter.getFieldValue', () => {
  const adapter = offline();

  it('reads a literal scalar by its natural name', async () => {
    const position = at('Company', '101', company());
    expect(await adapter.getFieldValue({ position, fieldId: 'Tagline' })).toBe('We make things');
    expect(await adapter.getFieldValue({ position, fieldId: 'Employees Latest' })).toBe(42);
  });

  it('takes the HQ city and country from the location flagged as the headquarters', async () => {
    const position = at('Company', '101', company());
    expect(await adapter.getFieldValue({ position, fieldId: 'HQ City' })).toBe('Berlin');
    expect(await adapter.getFieldValue({ position, fieldId: 'HQ Country' })).toBe('Germany');
  });

  it('falls back to the first location when nothing is flagged', async () => {
    const position = at('Company', '101', company({
      hq_locations: [{ id: 9, city: { name: 'Lyon' }, country: { name: 'France' } }],
    }));
    expect(await adapter.getFieldValue({ position, fieldId: 'HQ City' })).toBe('Lyon');
  });

  it('flattens a taxonomy list whether Dealroom spells it as objects or strings', async () => {
    const position = at('Company', '101', company());
    expect(await adapter.getFieldValue({ position, fieldId: 'Industries' })).toEqual(['fintech']);
    expect(await adapter.getFieldValue({ position, fieldId: 'Tags' })).toEqual(['saas']);
  });

  it('reads Website as the host alone, whatever spelling the URL carries', async () => {
    const bare = at('Company', '101', company({ website_url: 'acme.com' }));
    expect(await adapter.getFieldValue({ position: bare, fieldId: 'Website' })).toBe('acme.com');
    const full = at('Company', '102', company({ website_url: 'https://www.acme.com/about' }));
    expect(await adapter.getFieldValue({ position: full, fieldId: 'Website' })).toBe('acme.com');
    expect(await adapter.getFieldValue({ position: full, fieldId: 'Website URL' })).toBe(
      'https://www.acme.com/about',
    );
    const none = at('Company', '103', company({ website_url: null }));
    expect(await adapter.getFieldValue({ position: none, fieldId: 'Website' })).toBeNull();
  });

  it('reads the logo off the size map and the page off `url`', async () => {
    const position = at('Company', '101', company());
    expect(await adapter.getFieldValue({ position, fieldId: 'Logo URL' })).toBe(
      'https://img.example/acme.png',
    );
    expect(await adapter.getFieldValue({ position, fieldId: 'Dealroom URL' })).toBe(
      'https://dealroom.co/companies/acme',
    );
  });

  it('reads a Dealroom timestamp back as an ISO instant, in UTC', async () => {
    const position = at('Company', '101', company());
    expect(await adapter.getFieldValue({ position, fieldId: 'Created At' })).toBe(
      new Date(CREATED_MS).toISOString(),
    );
  });

  it('composes a round’s date from the year and month Dealroom splits it across', async () => {
    const position = at('Funding Round', '401', round());
    expect(await adapter.getFieldValue({ position, fieldId: 'Date' })).toBe(
      new Date(Date.UTC(2026, 4, 1)).toISOString(),
    );
    const undated = at('Funding Round', '402', round({ year: null, month: null }));
    expect(await adapter.getFieldValue({ position: undated, fieldId: 'Date' })).toBeNull();
  });

  it('tolerates a trimmed record, whose absent fields simply read null', async () => {
    const position = at('Company', '104', { id: 104, name: 'Bare' });
    expect(await adapter.getFieldValue({ position, fieldId: 'HQ City' })).toBeNull();
    expect(await adapter.getFieldValue({ position, fieldId: 'Logo URL' })).toBeNull();
    expect(await adapter.getFieldValue({ position, fieldId: 'Industries' })).toEqual([]);
  });

  it('refuses a position minted by another adapter', async () => {
    await expect(
      adapter.getFieldValue({
        position: makeStablePosition({ adapterType: 'evertrace', recordType: 'Company', recordId: 'x', data: {} }),
        fieldId: 'Name',
      }),
    ).rejects.toThrow(/different adapter/);
  });
});

// ── WHERE → search body ─────────────────────────────────────────────────────

describe('the WHERE pushdown', () => {
  it('sends a Name equality as an exact name search and a contains as a fuzzy one', () => {
    expect(companySearchFromWhere(cmp(prop('Name'), 'eq', value('Acme')))).toEqual({
      keyword: 'Acme',
      keywordType: 'name',
      keywordMatchType: 'exact',
      must: {},
    });
    expect(companySearchFromWhere(cmp(prop('Name'), 'contains', value('Acm')))).toEqual({
      keyword: 'Acm',
      keywordType: 'name',
      keywordMatchType: 'fuzzy',
      must: {},
    });
  });

  it('sends `contains` on a company list field as the terms `in` with the value on the left sends', () => {
    for (const field of ['Industries', 'Tags']) {
      const key = field.toLowerCase();
      const includes = companySearchFromWhere(cmp(prop(field), 'contains', value('fintech')));
      const membership = companySearchFromWhere(cmp(value('fintech'), 'in', prop(field)));
      expect(includes.must).toEqual({ [key]: ['fintech'] });
      expect(membership.must).toEqual(includes.must);
    }
  });

  it('sends a Website as an exact domain search, and prefers it over a Name in the same WHERE', () => {
    const request = companySearchFromWhere(
      and(cmp(prop('Name'), 'eq', value('Acme')), cmp(prop('Website'), 'eq', value('acme.com'))),
    );
    expect(request.keyword).toBe('acme.com');
    expect(request.keywordType).toBe('website_domain');
    expect(request.keywordMatchType).toBe('exact');
  });

  it('sends a Website contains as a fuzzy domain search', () => {
    const request = companySearchFromWhere(cmp(prop('Website'), 'contains', value('acme')));
    expect(request.keyword).toBe('acme');
    expect(request.keywordType).toBe('website_domain');
    expect(request.keywordMatchType).toBe('fuzzy');
  });

  // The full URL and Dealroom's domain keyword can never agree on a spelling —
  // one side carries the scheme, the other does not — so `Website URL` pushes
  // nothing and the engine satisfies it over what comes back.
  it('leaves a Website URL WHERE to the engine', () => {
    expect(
      companySearchFromWhere(cmp(prop('Website URL'), 'eq', value('https://acme.com'))),
    ).toEqual({ must: {} });
  });

  it('sends terms filters, range bounds and the location, all under form_data.must', () => {
    const request = companySearchFromWhere(
      and(
        cmp(prop('Industries'), 'in', list('fintech', 'saas')),
        cmp(prop('Growth Stage'), 'eq', value('early growth')),
        cmp(prop('HQ Country'), 'eq', value('Germany')),
        cmp(prop('Total Funding'), 'gte', value(1_000_000)),
        cmp(prop('Launch Year'), 'lt', value(2020)),
        cmp(prop('Created At'), 'gte', value('2026-09-01T00:00:00.000Z')),
      ),
    );
    expect(request.must).toEqual({
      industries: ['fintech', 'saas'],
      growth_stages: ['early growth'],
      hq_locations: ['Germany'],
      total_funding_min: 1_000_000,
      launch_year_max: 2020,
      created_utc_min: '2026-09-01 00:00:00',
    });
  });

  // 0.17 tests a list field by membership where 0.16 wrote `Industries == 'x'`:
  // the same request goes to Dealroom, not a fetch of every company.
  it('sends the value-on-the-left wire form `"fintech" IN Industries` (older cores) as it sends `Industries == "fintech"`', () => {
    const written = companySearchFromWhere(cmp(prop('Industries'), 'eq', value('fintech')));
    const membership = companySearchFromWhere(cmp(value('fintech'), 'in', prop('Industries')));
    expect(written.must).toEqual({ industries: ['fintech'] });
    expect(membership).toEqual(written);
    const bare = { type: 'edge_property', propertyTypeId: 'Tags' } as Expression;
    expect(companySearchFromWhere(cmp(value('saas'), 'in', bare)).must).toEqual({ tags: ['saas'] });
  });

  it('pushes nothing from an OR — a disjunct need not hold of every matching row', () => {
    const or: Expression = {
      type: 'logical',
      op: 'or',
      operands: [
        cmp(prop('Industries'), 'eq', value('fintech')),
        cmp(prop('Industries'), 'eq', value('health')),
      ],
    } as Expression;
    expect(companySearchFromWhere(or)).toEqual({ must: {} });
  });

  it('translates the investor, person and round WHEREs against their own filter names', () => {
    expect(
      investorSearchFromWhere(
        and(
          cmp(prop('Investor Type'), 'eq', value('vc')),
          cmp(prop('Investment Stages'), 'in', list('seed')),
          cmp(prop('HQ City'), 'eq', value('London')),
        ),
      ).must,
    ).toEqual({ investor_type: ['vc'], investment_stages: ['seed'], hq_locations: ['London'] });

    expect(
      personSearchFromWhere(
        and(
          cmp(prop('Gender'), 'eq', value('female')),
          cmp(prop('Backgrounds'), 'in', list('Big Tech')),
          cmp(prop('Is Strong Founder'), 'eq', value(true)),
          cmp(prop('HQ Country'), 'eq', value('Germany')),
        ),
      ).must,
    ).toEqual({
      gender: ['female'],
      backgrounds: ['Big Tech'],
      is_strong_founder: ['true'],
      locations: ['Germany'],
    });

    expect(
      fundingRoundSearchFromWhere(
        and(
          cmp(prop('Round'), 'in', list('SERIES A', 'SERIES B')),
          cmp(prop('Amount'), 'gte', value(1_000_000)),
          cmp(prop('Date'), 'gte', value('2026-01-01T00:00:00.000Z')),
          cmp(prop('Is Verified'), 'eq', value(true)),
          cmp(prop('Company Industries'), 'contains', value('fintech')),
          cmp(prop('Company Locations'), 'in', list('Germany', 'France')),
        ),
      ).must,
    ).toEqual({
      rounds: ['SERIES A', 'SERIES B'],
      amount_min: 1_000_000,
      date_min: '2026-01-01 00:00:00',
      is_verified: ['true'],
      industries: ['fintech'],
      hq_locations: ['Germany', 'France'],
    });
  });

  it('reads the three role flags a team sub-resource narrows by itself', () => {
    expect(
      teamRequestFromWhere(
        and(cmp(prop('Is Founder'), 'eq', value(true)), cmp(prop('Is Partner'), 'eq', value(false))),
      ),
    ).toEqual({ isFounder: true, isPartner: false });
  });
});

// ── ORDER BY → sort ─────────────────────────────────────────────────────────

describe('the ORDER BY pushdown', () => {
  it('maps a sortable field to Dealroom’s key, `-` prefixed when descending', () => {
    expect(sortFromOrderBy(DEALROOM_COMPANY_TYPE_ID, { fieldId: 'Total Funding', direction: 'desc' }))
      .toBe('-total_funding');
    expect(sortFromOrderBy(DEALROOM_COMPANY_TYPE_ID, { fieldId: 'Created At', direction: 'asc' }))
      .toBe('created_utc');
    expect(sortFromOrderBy(DEALROOM_FUNDING_ROUND_TYPE_ID, { fieldId: 'Date', direction: 'desc' }))
      .toBe('-date');
  });

  it('answers undefined for a field Dealroom cannot sort by, so the engine sorts', () => {
    expect(sortFromOrderBy(DEALROOM_COMPANY_TYPE_ID, { fieldId: 'Tagline', direction: 'asc' }))
      .toBeUndefined();
  });
});

// ── traversal ───────────────────────────────────────────────────────────────

describe('DealroomAdapter.getRelated — root collections', () => {
  const meta = makeMetaPosition('dealroom');

  it('lands each collection on its own type', async () => {
    const adapter = adapterWith(fakeClient());
    const cases: Array<[string, string]> = [
      ['Companies', 'Company'],
      ['Investors', 'Investor'],
      ['People', 'Person'],
      ['Funding Rounds', 'Funding Round'],
    ];
    for (const [collection, recordType] of cases) {
      const related = await adapter.getRelated({
        position: meta,
        fieldId: collection,
        direction: 'outgoing',
      });
      expect(related).toHaveLength(1);
      expect(related[0].position.recordType).toBe(recordType);
    }
  });

  it('sends the translated WHERE, the sort and the limit in one search', async () => {
    const searchCompanies = jest.fn(async (_r: DealroomSearchRequest) => page([company()]));
    const adapter = adapterWith(fakeClient({ searchCompanies }));
    await adapter.getRelated({
      position: meta,
      fieldId: 'Companies',
      direction: 'outgoing',
      where: cmp(prop('Growth Stage'), 'eq', value('early growth')),
      orderBy: { fieldId: 'Total Funding', direction: 'desc' },
      limit: 5,
    });
    expect(searchCompanies).toHaveBeenCalledTimes(1);
    const request = searchCompanies.mock.calls[0][0];
    expect(request.must).toEqual({ growth_stages: ['early growth'] });
    expect(request.sort).toBe('-total_funding');
    expect(request.limit).toBe(5);
    expect(request.offset).toBe(0);
    expect(request.fields).toContain('hq_locations');
  });

  // Dealroom matches an industry with its children: `fintech` also finds the
  // `payments` companies. By name, the first two it answers are not fintech.
  const byIndustry = () => [
    company({ id: 1, name: 'Aardvark Pay', industries: [{ id: 2, name: 'payments' }] }),
    company({ id: 2, name: 'Abacus Pay', industries: [{ id: 2, name: 'payments' }] }),
    company({ id: 3, name: 'Acme', industries: [{ id: 1, name: 'fintech' }] }),
    company({ id: 4, name: 'Apex', industries: [{ id: 1, name: 'fintech' }] }),
  ];
  const paging = (rows: DealroomCompany[]) =>
    jest.fn(async (request: DealroomSearchRequest) => {
      const offset = request.offset ?? 0;
      return { total: rows.length, items: rows.slice(offset, offset + (request.limit ?? 100)) };
    });

  it('reads past the LIMIT on an industry, which Dealroom matches with its children, so the exact two can be cut', async () => {
    const searchCompanies = paging(byIndustry());
    const related = await adapterWith(fakeClient({ searchCompanies })).getRelated({
      position: meta,
      fieldId: 'Companies',
      direction: 'outgoing',
      where: cmp(prop('Industries'), 'contains', value('fintech')),
      orderBy: { fieldId: 'Name', direction: 'asc' },
      limit: 2,
    });
    expect(searchCompanies.mock.calls[0][0].limit).toBe(100);
    expect(related.map((r) => positionRecordId(r.position))).toEqual(expect.arrayContaining(['3', '4']));
  });

  it('reads past the LIMIT under a NOT, which the search does not send', async () => {
    const searchCompanies = paging(byIndustry());
    await adapterWith(fakeClient({ searchCompanies })).getRelated({
      position: meta,
      fieldId: 'Companies',
      direction: 'outgoing',
      where: { type: 'not', expression: cmp(prop('Growth Stage'), 'eq', value('seed')) } as Expression,
      orderBy: { fieldId: 'Name', direction: 'asc' },
      limit: 2,
    });
    expect(searchCompanies.mock.calls[0][0].limit).toBe(100);
  });

  it('stops at the LIMIT on Growth Stage IN, which Dealroom applies exactly', async () => {
    const searchCompanies = paging(byIndustry());
    const related = await adapterWith(fakeClient({ searchCompanies })).getRelated({
      position: meta,
      fieldId: 'Companies',
      direction: 'outgoing',
      where: cmp(prop('Growth Stage'), 'in', { type: 'list', elements: [value('seed'), value('early growth')] } as Expression),
      orderBy: { fieldId: 'Name', direction: 'asc' },
      limit: 2,
    });
    expect(searchCompanies).toHaveBeenCalledTimes(1);
    expect(searchCompanies.mock.calls[0][0]).toMatchObject({ limit: 2, must: { growth_stages: ['seed', 'early growth'] } });
    expect(related).toHaveLength(2);
  });

  it('drops the limit when the ORDER BY could not travel — the engine sorts and slices', async () => {
    const searchCompanies = jest.fn(async (_r: DealroomSearchRequest) => page([company()]));
    const adapter = adapterWith(fakeClient({ searchCompanies }));
    await adapter.getRelated({
      position: meta,
      fieldId: 'Companies',
      direction: 'outgoing',
      orderBy: { fieldId: 'Tagline', direction: 'asc' },
      limit: 2,
    });
    expect(searchCompanies.mock.calls[0][0].limit).toBe(100);
    expect(searchCompanies.mock.calls[0][0].sort).toBeUndefined();
  });

  it('asks Dealroom for a company term and stamps it on the rounds it found, so the WHERE holds of them again', async () => {
    const searchFundingRounds = jest.fn(async (_r: DealroomSearchRequest) => page([round()]));
    const adapter = adapterWith(fakeClient({ searchFundingRounds }));
    const related = await adapter.getRelated({
      position: meta,
      fieldId: 'Funding Rounds',
      direction: 'outgoing',
      where: and(cmp(prop('Company Locations'), 'contains', value('Europe')), cmp(prop('Round'), 'eq', value('SERIES A'))),
    });
    expect(searchFundingRounds).toHaveBeenCalledTimes(1);
    expect(searchFundingRounds.mock.calls[0][0].must).toEqual({ hq_locations: ['Europe'], rounds: ['SERIES A'] });
    const position = related[0].position;
    expect(await adapter.getFieldValue({ position, fieldId: 'Company Locations' })).toEqual(['Lyon', 'France', 'Berlin', 'Germany', 'Europe']);
  });

  it('asks an OR of company terms one term at a time, so each round carries only the terms that found it', async () => {
    const searchFundingRounds = jest.fn(async (request: DealroomSearchRequest) => {
      const terms = request.must?.['industries'];
      return page(Array.isArray(terms) && terms[0] === 'ai' ? [round({ id: 402 })] : [round({ id: 401 }), round({ id: 402 })]);
    });
    const adapter = adapterWith(fakeClient({ searchFundingRounds }));
    const either = { type: 'logical', op: 'or', operands: [cmp(prop('Company Industries'), 'contains', value('climate')), cmp(prop('Company Industries'), 'contains', value('ai'))] } as Expression;
    const related = await adapter.getRelated({ position: meta, fieldId: 'Funding Rounds', direction: 'outgoing', where: either });
    expect(searchFundingRounds.mock.calls.map((call) => call[0].must)).toEqual([{ industries: ['climate'] }, { industries: ['ai'] }]);
    const read = await Promise.all(related.map(async (r) => [await adapter.getFieldValue({ position: r.position, fieldId: 'Id' }), await adapter.getFieldValue({ position: r.position, fieldId: 'Company Industries' })]));
    expect(read).toEqual([[401, ['fintech', 'climate']], [402, ['fintech', 'climate', 'ai']]]);
  });

  // `"Europe" IN r.\`Company Locations\`` is the value-on-the-left wire form
  // an older core still sends for `List.includes`: it asks and stamps the
  // terms exactly as the field-on-the-left `contains` does.
  for (const [field, term, key] of [['Company Industries', 'climate', 'industries'], ['Company Locations', 'Europe', 'hq_locations']] as const) {
    it(`stamps ${field} for the value-on-the-left \`in\` form (older cores), as for \`contains\``, async () => {
      for (const where of [cmp(prop(field), 'contains', value(term)), cmp(value(term), 'in', prop(field))]) {
        const searchFundingRounds = jest.fn(async (_r: DealroomSearchRequest) => page([round()]));
        const adapter = adapterWith(fakeClient({ searchFundingRounds }));
        const related = await adapter.getRelated({ position: meta, fieldId: 'Funding Rounds', direction: 'outgoing', where });
        expect(searchFundingRounds.mock.calls[0][0].must).toEqual({ [key]: [term] });
        expect(await adapter.getFieldValue({ position: related[0].position, fieldId: field })).toEqual(expect.arrayContaining([term]));
      }
    });

    it(`asks an OR of ${field} terms one at a time in the value-on-the-left \`in\` form (older cores), as for \`contains\``, async () => {
      const either = { type: 'logical', op: 'or', operands: [cmp(value(term), 'in', prop(field)), cmp(value('other'), 'in', prop(field))] } as Expression;
      const searchFundingRounds = jest.fn(async (_r: DealroomSearchRequest) => page([round()]));
      const adapter = adapterWith(fakeClient({ searchFundingRounds }));
      const related = await adapter.getRelated({ position: meta, fieldId: 'Funding Rounds', direction: 'outgoing', where: either });
      expect(searchFundingRounds.mock.calls.map((call) => call[0].must)).toEqual([{ [key]: [term] }, { [key]: ['other'] }]);
      expect(await adapter.getFieldValue({ position: related[0].position, fieldId: field })).toEqual(expect.arrayContaining([term, 'other']));
    });
  }

  it('refuses two company-term conjuncts on one field: Dealroom matches any of a field\'s terms, never all', async () => {
    const adapter = adapterWith(fakeClient());
    await expect(
      adapter.getRelated({
        position: meta,
        fieldId: 'Funding Rounds',
        direction: 'outgoing',
        where: and(cmp(prop('Company Industries'), 'contains', value('fintech')), cmp(prop('Company Industries'), 'contains', value('ai'))),
      }),
    ).rejects.toThrow(/Dealroom matches a round's Company Industries by any of its terms, never by all/);
  });

  it('fails loudly rather than truncating when a walk pages past the offset ceiling', async () => {
    // A client that always answers a full page drives the walk past the cap;
    // the real client refuses the request, so mirror that here.
    const searchCompanies = jest.fn(async (request: DealroomSearchRequest) => {
      if ((request.offset ?? 0) > DEALROOM_MAX_OFFSET) throw new DealroomOffsetCapError('/companies');
      return {
        total: 25_000,
        items: Array.from({ length: 100 }, (_, i) => company({ id: 1000 + i })),
      };
    });
    const adapter = adapterWith(fakeClient({ searchCompanies }));
    await expect(
      adapter.getRelated({ position: meta, fieldId: 'Companies', direction: 'outgoing' }),
    ).rejects.toThrow(/10000 results.*for Growth Stage, == or IN/);
  });
});

describe('DealroomAdapter.iterateRelatedPage — a search paged through the engine', () => {
  const meta = makeMetaPosition('dealroom');
  const fintech = { position: meta, fieldId: 'Companies', direction: 'outgoing' as const, where: cmp(prop('Industries'), 'contains', value('fintech')), orderBy: { fieldId: 'Created At', direction: 'desc' as const } };

  /** 2,000 companies, newest first: every seventh is in fintech itself, the
   *  rest in a child industry Dealroom's search for fintech also answers. */
  const corpus = Array.from({ length: 2_000 }, (_, i) =>
    company({
      id: 10_000 + i,
      name: `Company ${i}`,
      industries: [{ id: 1, name: i % 7 === 0 ? 'fintech' : 'payments' }],
      created_utc: new Date(Date.UTC(2026, 0, 1) - i * 60_000).toISOString().replace('T', ' ').slice(0, 19),
    }),
  );
  const searching = () =>
    jest.fn(async (request: DealroomSearchRequest) => {
      if ((request.offset ?? 0) > DEALROOM_MAX_OFFSET) throw new DealroomOffsetCapError('/companies');
      const offset = request.offset ?? 0;
      return { total: corpus.length, items: corpus.slice(offset, offset + (request.limit ?? 100)) };
    });

  /** What the engine keeps of a company the search answered: the program's
   *  own test, `List.includes(c.Industries, "fintech")`, which drops a child
   *  industry. */
  const kept = async (adapter: DealroomAdapter, position: unknown) =>
    ((await adapter.getFieldValue({ position, fieldId: 'Industries' } as never)) as string[]).includes('fintech');
  const createdAt = async (adapter: DealroomAdapter, position: unknown) =>
    String(await adapter.getFieldValue({ position, fieldId: 'Created At' } as never));
  /** The engine's sort and cut over what it kept: Created At, newest first. */
  const firstFive = async (adapter: DealroomAdapter, positions: unknown[]) => {
    const keyed = await Promise.all(positions.map(async (position) => ({ position, at: await createdAt(adapter, position) })));
    return keyed
      .sort((a, b) => (a.at < b.at ? 1 : a.at > b.at ? -1 : 0))
      .slice(0, 5)
      .map(({ position }) => positionRecordId(position as never));
  };

  it('answers the owner\'s example in one page, the same five companies reading everything answers', async () => {
    const searchCompanies = searching();
    const adapter = adapterWith(fakeClient({ searchCompanies }));
    // The engine: a page at a time, each page's companies tested, stopping
    // once five are kept (the LIMIT is withheld: Industries is matched loosely).
    const paged: unknown[] = [];
    let cursor: unknown;
    do {
      const page = await adapter.iterateRelatedPage(fintech, cursor);
      for (const item of page.items) if (await kept(adapter, item.position)) paged.push(item.position);
      cursor = page.nextCursor;
    } while (cursor !== undefined && paged.length < 5);
    expect(searchCompanies).toHaveBeenCalledTimes(1);
    expect(searchCompanies.mock.calls[0][0]).toMatchObject({ sort: '-created_utc', limit: 100, offset: 0 });

    const whole = adapterWith(fakeClient({ searchCompanies: searching() }));
    const everything = await whole.getRelated(fintech);
    const keptOfAll = [];
    for (const item of everything) if (await kept(whole, item.position)) keptOfAll.push(item.position);
    expect(everything).toHaveLength(2_000);
    expect(await firstFive(adapter, paged)).toEqual(await firstFive(whole, keptOfAll));
    expect(await firstFive(adapter, paged)).toEqual(['10000', '10007', '10014', '10021', '10028']);
  });

  it('pages newest first when the walk asks no order, and names the next row as the cursor', async () => {
    const searchCompanies = searching();
    const adapter = adapterWith(fakeClient({ searchCompanies }));
    const first = await adapter.iterateRelatedPage({ position: meta, fieldId: 'Companies', direction: 'outgoing' });
    expect(first.nextCursor).toBe(100);
    const last = await adapter.iterateRelatedPage({ position: meta, fieldId: 'Companies', direction: 'outgoing' }, 1_900);
    expect(last.nextCursor).toBeUndefined();
    expect(searchCompanies.mock.calls.map((call) => [call[0].sort, call[0].offset])).toEqual([['-created_utc', 0], ['-created_utc', 1_900]]);
  });

  it('takes a LIMIT it applies exactly, and ends its pages there', async () => {
    const searchCompanies = searching();
    const adapter = adapterWith(fakeClient({ searchCompanies }));
    const exact = { position: meta, fieldId: 'Companies', direction: 'outgoing' as const, where: cmp(prop('Growth Stage'), 'eq', value('seed')), orderBy: { fieldId: 'Created At', direction: 'desc' as const }, limit: 5 };
    const page = await adapter.iterateRelatedPage(exact);
    expect(page.items).toHaveLength(5);
    expect(page.nextCursor).toBeUndefined();
    expect(searchCompanies.mock.calls[0][0]).toMatchObject({ limit: 5, offset: 0 });
  });

  it('still fails with its own message past 10,000 rows', async () => {
    const adapter = adapterWith(fakeClient({ searchCompanies: searching() }));
    await expect(adapter.iterateRelatedPage(fintech, 10_100)).rejects.toThrow(/10000 results.*for Growth Stage, == or IN/);
  });

  it('answers every other walk whole, as one page', async () => {
    const adapter = adapterWith(fakeClient());
    const rounds = await adapter.iterateRelatedPage({ position: at('Company', '101', company()), fieldId: 'Funding Rounds', direction: 'outgoing' });
    expect(rounds.items.map((r) => r.position.recordType)).toEqual(['Funding Round']);
    expect(rounds.nextCursor).toBeUndefined();
  });

  it('refuses a cursor it did not mint', async () => {
    await expect(adapterWith(fakeClient()).iterateRelatedPage(fintech, 'next')).rejects.toThrow(/unrecognised page cursor "next"/);
  });
});

describe('DealroomAdapter.getRelated — edges below the root', () => {
  it('fetches a company’s rounds, investors, team and similar companies from their own endpoints', async () => {
    const listCompanyTeam = jest.fn(async () => page([teamMember()]));
    const adapter = adapterWith(fakeClient({ listCompanyTeam }));
    const position = at('Company', '101', company());

    const rounds = await adapter.getRelated({ position, fieldId: 'Funding Rounds', direction: 'outgoing' });
    expect(rounds.map((r) => r.position.recordType)).toEqual(['Funding Round']);

    const investors = await adapter.getRelated({ position, fieldId: 'Investors', direction: 'outgoing' });
    expect(investors.map((r) => positionRecordId(r.position))).toEqual(['201']);

    const similar = await adapter.getRelated({ position, fieldId: 'Similar Companies', direction: 'outgoing' });
    expect(similar.map((r) => positionRecordId(r.position))).toEqual(['103']);

    const team = await adapter.getRelated({
      position,
      fieldId: 'Team',
      direction: 'outgoing',
      where: cmp(prop('Is Founder'), 'eq', value(true)),
      limit: 10,
    });
    // The membership node is keyed on the PAIR, so one founder at two companies
    // is two nodes rather than one.
    expect(positionRecordId(team[0].position)).toBe('101:301');
    expect(team[0].position.recordType).toBe('Team Member');
    expect(listCompanyTeam).toHaveBeenCalledWith('101', {
      limit: 10,
      offset: 0,
      isFounder: true,
    });
  });

  it('fetches an investor’s investments, rounds, co-investors, funds and team', async () => {
    const adapter = adapterWith(fakeClient());
    const position = at('Investor', '201', investor());
    expect(
      (await adapter.getRelated({ position, fieldId: 'Investments', direction: 'outgoing' }))
        .map((r) => r.position.recordType),
    ).toEqual(['Company']);
    expect(
      (await adapter.getRelated({ position, fieldId: 'Co-Investors', direction: 'outgoing' }))
        .map((r) => positionRecordId(r.position)),
    ).toEqual(['202']);
    const funds = await adapter.getRelated({ position, fieldId: 'Funds', direction: 'outgoing' });
    expect(funds[0].position.recordType).toBe('Fund');
    expect(positionRecordId(funds[0].position)).toBe('201:501');
  });

  it('reads a person’s companies off the person, with no extra fetch', async () => {
    const adapter = adapterWith(fakeClient());
    const related = await adapter.getRelated({
      position: at('Person', '301', person()),
      fieldId: 'Companies',
      direction: 'outgoing',
    });
    expect(related.map((r) => positionRecordId(r.position))).toEqual(['102']);
  });

  it('reads a round’s company and participations inline, and resolves each one hop further', async () => {
    const getPerson = jest.fn(async () => person());
    const getInvestor = jest.fn(async () => investor());
    const adapter = adapterWith(fakeClient({ getPerson, getInvestor }));

    const roundPosition = at('Funding Round', '401', round());
    const company = await adapter.getRelated({ position: roundPosition, fieldId: 'Company', direction: 'outgoing' });
    expect(company.map((r) => positionRecordId(r.position))).toEqual(['101']);

    const participations = await adapter.getRelated({ position: roundPosition, fieldId: 'Investors', direction: 'outgoing' });
    expect(participations[0].position.recordType).toBe('Round Investor');
    expect(positionRecordId(participations[0].position)).toBe('401:201');

    const resolved = await adapter.getRelated({
      position: at('Round Investor', '401:201', { id: 201, name: 'Index Ventures', lead: true }),
      fieldId: 'Investor',
      direction: 'outgoing',
    });
    expect(getInvestor).toHaveBeenCalledWith('201');
    expect(resolved[0].position.recordType).toBe('Investor');

    const member = await adapter.getRelated({
      position: at('Team Member', '101:301', teamMember()),
      fieldId: 'Person',
      direction: 'outgoing',
    });
    expect(getPerson).toHaveBeenCalledWith('301');
    expect(member[0].position.recordType).toBe('Person');
  });

  it('keeps the pair id round-trippable', () => {
    expect(decodePairId(encodePairId({ parentId: '101', childId: '301' }))).toEqual({
      parentId: '101',
      childId: '301',
    });
    expect(decodePairId('101')).toBeUndefined();
  });
});

// ── read-back ───────────────────────────────────────────────────────────────

describe('DealroomAdapter.readRecord', () => {
  it('re-reads the three entities Dealroom serves by id, and nothing else', async () => {
    const adapter = adapterWith(fakeClient());
    expect(await adapter.readRecord({ recordType: 'Company', externalId: '101' })).toMatchObject({ id: 101 });
    expect(await adapter.readRecord({ recordType: 'Investor', externalId: '201' })).toMatchObject({ id: 201 });
    expect(await adapter.readRecord({ recordType: 'Person', externalId: '301' })).toMatchObject({ id: 301 });
    // Rounds, memberships, participations and funds have no endpoint behind them.
    expect(await adapter.readRecord({ recordType: 'Funding Round', externalId: '401' })).toBeNull();
    expect(await adapter.readRecord({ recordType: 'Fund', externalId: '201:501' })).toBeNull();
  });
});

// ── the poll ────────────────────────────────────────────────────────────────

describe('pollDealroom', () => {
  const poll = (client: DealroomApiClient, input: { filter?: unknown; cursor?: unknown }) =>
    pollDealroom(client, { edge: 'Funding Rounds', ...input });
  const ids = (answer: Awaited<ReturnType<typeof pollDealroom>>) => answer.arrivals.map((a) => ('identity' in a ? a.identity : ''));
  const compare = (field: string, op: string, right: unknown) => ({
    type: 'compare',
    op,
    left: { type: 'property', propertyTypeId: field, fieldOnly: true },
    right: { type: 'static', value: right },
  });
  const conjunction = (...operands: unknown[]) => ({ type: 'logical', op: 'and', operands });

  it('first poll sets the cursor and delivers nothing (no backfill)', async () => {
    const searchFundingRounds = jest.fn(async () => page([round()]));
    const { arrivals, cursor } = await poll(fakeClient({ searchFundingRounds }), {});
    expect(arrivals).toEqual([]);
    expect((cursor as { createdAfter: number }).createdAfter).toBeGreaterThan(0);
    expect(searchFundingRounds).not.toHaveBeenCalled();
  });

  it("a polled round's landing carries what its edges read: a run fired on it walks to its Company and its Investors", async () => {
    const searchFundingRounds = jest.fn(async () => page([round({ created_utc: '2026-09-10 09:00:00' })]));
    const { arrivals } = await poll(fakeClient({ searchFundingRounds }), { cursor: { createdAfter: CREATED_MS - 1 } });
    const arrival = arrivals[0];
    if (arrival === undefined || !('landing' in arrival)) throw new Error('the round arrives');
    // As the engine seeds a fired function's parameter: the landing's own fields.
    const fired = at('Funding Round', '401', arrival.landing.fields);
    const adapter = adapterWith(fakeClient());
    const company = await adapter.getRelated({ position: fired, fieldId: 'Company', direction: 'outgoing' });
    expect(company.map((r) => positionRecordId(r.position))).toEqual(['101']);
    const investors = await adapter.getRelated({ position: fired, fieldId: 'Investors', direction: 'outgoing' });
    expect(investors.map((r) => positionRecordId(r.position))).toEqual(['401:201']);
  });

  it('a later poll delivers each round on Funding Rounds, oldest first, about its company, and advances the cursor', async () => {
    const older = round({ id: 401, created_utc: '2026-09-10 08:00:00' });
    const newer = round({ id: 402, created_utc: '2026-09-10 09:00:00' });
    const searchFundingRounds = jest.fn(async () => page([newer, older]));
    const answer = await poll(fakeClient({ searchFundingRounds }), { cursor: { createdAfter: CREATED_MS - 1 } });
    expect(ids(answer)).toEqual(['401', '402']);
    expect(answer.arrivals[0]).toMatchObject({
      edge: 'Funding Rounds',
      occurredAt: new Date(CREATED_MS).toISOString(),
      about: { recordType: 'Company', externalId: '101' },
      landing: {
        recordId: '401',
        recordType: 'Funding Round',
        fields: expect.objectContaining({ Round: 'SERIES A', round: 'SERIES A', 'Company Industries': ['fintech'], 'Company Locations': ['Lyon', 'France', 'Berlin', 'Germany'] }),
      },
    });
    expect((answer.cursor as { createdAfter: number }).createdAfter).toBe(parseDealroomInstant('2026-09-10 09:00:00'));
  });

  it('asks Dealroom for rounds recorded since the cursor, with the terms it takes sent as its filters', async () => {
    const searchFundingRounds = jest.fn(async (_r: DealroomSearchRequest) =>
      page([round({ created_utc: '2026-09-10 09:00:00' })]),
    );
    const answer = await poll(fakeClient({ searchFundingRounds }), {
      cursor: { createdAfter: CREATED_MS },
      filter: conjunction(
        compare('Round', 'in', ['SERIES A']),
        compare('Company Industries', 'contains', 'fintech'),
        compare('Company Locations', 'contains', 'Europe'),
      ),
    });
    expect(searchFundingRounds).toHaveBeenCalledTimes(1);
    const request = searchFundingRounds.mock.calls[0][0];
    expect(request.must).toEqual({
      rounds: ['SERIES A'],
      industries: ['fintech'],
      hq_locations: ['Europe'],
      created_utc_min: CREATED_UTC,
    });
    expect(request.sort).toBe('created_utc');
    // Dealroom judged them; a region is not a name the round lists, so the round is not judged again.
    expect(answer.arrivals).toHaveLength(1);
    expect(answer.arrivals[0]).toMatchObject({ takenApplied: true });
  });

  it('sends an OR of company terms as one terms filter, Dealroom matching any of them', async () => {
    const searchFundingRounds = jest.fn(async (_r: DealroomSearchRequest) => page([round({ created_utc: '2026-09-10 09:00:00' })]));
    const either = { type: 'logical', op: 'or', operands: [compare('Company Locations', 'contains', 'Europe'), compare('Company Locations', 'contains', 'US')] };
    const answer = await poll(fakeClient({ searchFundingRounds }), { cursor: { createdAfter: CREATED_MS }, filter: either });
    expect(searchFundingRounds.mock.calls[0][0].must).toEqual({ hq_locations: ['Europe', 'US'], created_utc_min: CREATED_UTC });
    expect(answer.arrivals).toHaveLength(1);
    expect(answer.arrivals[0]).toMatchObject({ takenApplied: true });
  });

  it('judges the rest of the taken filter over the round', async () => {
    const big = round({ id: 401, amount: 9_000_000, created_utc: '2026-09-10 09:00:00' });
    const small = round({ id: 402, amount: 1_000_000, created_utc: '2026-09-10 10:00:00' });
    const searchFundingRounds = jest.fn(async (_r: DealroomSearchRequest) => page([big, small]));
    const answer = await poll(fakeClient({ searchFundingRounds }), {
      cursor: { createdAfter: CREATED_MS },
      filter: compare('Amount', 'gte', 5_000_000),
    });
    expect(ids(answer)).toEqual(['401']);
    expect(searchFundingRounds.mock.calls[0][0].must).toEqual({ created_utc_min: CREATED_UTC });
    // The cursor passes the round that did not match, so it is not looked at again.
    expect((answer.cursor as { createdAfter: number }).createdAfter).toBe(parseDealroomInstant('2026-09-10 10:00:00'));
  });

  it('leaves a filter it cannot read to the host: nothing sent, nothing claimed applied', async () => {
    const searchFundingRounds = jest.fn(async (_r: DealroomSearchRequest) => page([round({ created_utc: '2026-09-10 09:00:00' })]));
    const unreadable = { type: 'compare', op: 'eq', left: { type: 'property', propertyTypeId: 'Round' }, right: { type: 'property', propertyTypeId: 'Currency' } };
    const answer = await poll(fakeClient({ searchFundingRounds }), { cursor: { createdAfter: CREATED_MS }, filter: unreadable });
    expect(searchFundingRounds.mock.calls[0][0].must).toEqual({ created_utc_min: CREATED_UTC });
    expect(answer.arrivals).toHaveLength(1);
    expect(answer.arrivals[0]).not.toHaveProperty('takenApplied');
  });

  it('drops the round that SET the cursor — Dealroom’s bound is inclusive', async () => {
    const searchFundingRounds = jest.fn(async () => page([round({ created_utc: CREATED_UTC })]));
    const { arrivals } = await poll(fakeClient({ searchFundingRounds }), { cursor: { createdAfter: CREATED_MS } });
    expect(arrivals).toEqual([]);
  });

  it('refuses two company-term conjuncts on one field, by name, rather than matching nothing', async () => {
    const searchFundingRounds = jest.fn(async () => page([round()]));
    const both = conjunction(compare('Company Industries', 'contains', 'fintech'), compare('Company Industries', 'contains', 'ai'));
    await expect(poll(fakeClient({ searchFundingRounds }), { filter: both, cursor: { createdAfter: CREATED_MS - 1 } })).rejects.toThrow(
      /Dealroom matches a round's Company Industries by any of its terms, never by all.*listen on Funding Rounds/,
    );
    expect(searchFundingRounds).not.toHaveBeenCalled();
  });

  it('refuses an edge it does not have, by name', async () => {
    await expect(pollDealroom(fakeClient({}), { edge: 'Companies', cursor: { createdAfter: CREATED_MS } })).rejects.toThrow(
      '@lf/dealroom: no edge Companies to poll (its listenable edge is Funding Rounds)',
    );
  });
});
