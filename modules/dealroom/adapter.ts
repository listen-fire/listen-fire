// Dealroom adapter — the market-intelligence database: companies, investors,
// people and funding rounds, and the relationships between them.
//
// Dealroom is READ-ONLY and a POLLED source: there are no webhooks anywhere in
// the API, so a funding round's arrival is the module's `poll` (poll.ts). This
// is the read half. The type graph itself is `schema.ts`; the WHERE and ORDER BY
// pushdown is `filter.ts`.

import type {
  Adapter,
  EdgesFromResult,
  GetFieldValueInput,
  GetRelatedInput,
  ReadInput,
  RelatedPage,
  RelatedResult,
} from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';

import {
  ADAPTER_META_TYPE_ID,
  META_RECORD_TYPE,
  makeStablePosition,
  positionData,
  positionRecordId,
} from 'movement-engine/public/catalog';
import { BaseAdapter } from 'module-kit/adapter/base';
import { uniformWalk } from 'module-kit/adapter/hop';
import {
  DealroomApiError,
  DEALROOM_MAX_LIMIT,
  labelsOf,
  parseDealroomInstant,
  type DealroomApiClient,
  type DealroomCompany,
  type DealroomFund,
  type DealroomFundingRound,
  type DealroomInvestor,
  type DealroomLabelList,
  type DealroomMustFilters,
  type DealroomPage,
  type DealroomPerson,
  type DealroomRoundInvestor,
  type DealroomSearchRequest,
  type DealroomSubResourceRequest,
  type DealroomTeamMember,
} from './api_client';
import { DEALROOM_MANIFEST } from './manifest';
import {
  appliesWhereExactly,
  askedCompanyTerms,
  orderIsPushable,
  SUB_RESOURCE,
  TEAM_SUB_RESOURCE,
  searchFromWhere,
  type AskedTerms,
  sortFromOrderBy,
  teamRequestFromWhere,
} from './filter';
import {
  DEALROOM_NATURAL_ORDER,
  DEALROOM_ROOT,
  DEALROOM_SEARCH_FIELDS,
  DEALROOM_DATABASE_DESCRIPTOR,
  describeDealroomType,
  dealroomEntryPoints,
} from './schema';
import {
  DEALROOM_ADAPTER_TYPE,
  DEALROOM_COMPANIES_COLLECTION,
  DEALROOM_COMPANY_DISPLAY_NAME,
  DEALROOM_COMPANY_INDUSTRIES_FIELD,
  DEALROOM_COMPANY_INDUSTRIES_FIELD_ID,
  DEALROOM_COMPANY_INVESTORS_EDGE,
  DEALROOM_COMPANY_LOCATIONS_FIELD,
  DEALROOM_COMPANY_LOCATIONS_FIELD_ID,
  DEALROOM_COMPANY_ROUNDS_EDGE,
  DEALROOM_COMPANY_SIMILAR_EDGE,
  DEALROOM_COMPANY_TEAM_EDGE,
  DEALROOM_COMPANY_TYPE_ID,
  DEALROOM_DATABASE_TYPE_ID,
  DEALROOM_FUNDING_ROUNDS_COLLECTION,
  DEALROOM_FUNDING_ROUND_DISPLAY_NAME,
  DEALROOM_FUNDING_ROUND_TYPE_ID,
  DEALROOM_FUND_DISPLAY_NAME,
  DEALROOM_FUND_TYPE_ID,
  DEALROOM_INVESTORS_COLLECTION,
  DEALROOM_INVESTOR_CO_INVESTORS_EDGE,
  DEALROOM_INVESTOR_DISPLAY_NAME,
  DEALROOM_INVESTOR_FUNDS_EDGE,
  DEALROOM_INVESTOR_INVESTMENTS_EDGE,
  DEALROOM_INVESTOR_ROUNDS_EDGE,
  DEALROOM_INVESTOR_TEAM_EDGE,
  DEALROOM_INVESTOR_TYPE_ID,
  DEALROOM_PEOPLE_COLLECTION,
  DEALROOM_PERSON_COMPANIES_EDGE,
  DEALROOM_PERSON_DISPLAY_NAME,
  DEALROOM_PERSON_TYPE_ID,
  DEALROOM_ROUND_COMPANY_EDGE,
  DEALROOM_ROUND_INVESTORS_EDGE,
  DEALROOM_ROUND_INVESTOR_DISPLAY_NAME,
  DEALROOM_ROUND_INVESTOR_INVESTOR_EDGE,
  DEALROOM_ROUND_INVESTOR_TYPE_ID,
  DEALROOM_TEAM_MEMBER_DISPLAY_NAME,
  DEALROOM_TEAM_MEMBER_PERSON_EDGE,
  DEALROOM_TEAM_MEMBER_TYPE_ID,
  decodePairId,
  encodePairId,
} from './types';

export {
  DEALROOM_ADAPTER_TYPE,
  DEALROOM_COMPANY_TYPE_ID,
  DEALROOM_DATABASE_TYPE_ID,
  DEALROOM_FUNDING_ROUND_TYPE_ID,
  DEALROOM_INVESTOR_TYPE_ID,
  DEALROOM_PERSON_TYPE_ID,
};

/** Display name → this adapter's internal typeId, for the reads that need to
 *  know WHICH type a position carries (the computed-field table below). */
/** Where the adapter and the poll get a credentialed client. */
export type DealroomClientSource = () => Promise<DealroomApiClient>;

const TYPE_ID_BY_DISPLAY_NAME: Record<string, string> = {
  [DEALROOM_COMPANY_DISPLAY_NAME]: DEALROOM_COMPANY_TYPE_ID,
  [DEALROOM_INVESTOR_DISPLAY_NAME]: DEALROOM_INVESTOR_TYPE_ID,
  [DEALROOM_PERSON_DISPLAY_NAME]: DEALROOM_PERSON_TYPE_ID,
  [DEALROOM_FUNDING_ROUND_DISPLAY_NAME]: DEALROOM_FUNDING_ROUND_TYPE_ID,
  [DEALROOM_TEAM_MEMBER_DISPLAY_NAME]: DEALROOM_TEAM_MEMBER_TYPE_ID,
  [DEALROOM_ROUND_INVESTOR_DISPLAY_NAME]: DEALROOM_ROUND_INVESTOR_TYPE_ID,
  [DEALROOM_FUND_DISPLAY_NAME]: DEALROOM_FUND_TYPE_ID,
};

/** Taxonomy lists Dealroom spells as `{id,name}` objects or bare strings —
 *  flattened to the names a movement reads. */
const LABEL_FIELDS = new Set([
  'industries',
  'sub_industries',
  'technologies',
  'tags',
  'investment_stages',
  'industry_experience',
  'location_experience',
  'backgrounds',
  'titles',
]);

/** Fields whose stored value is a Dealroom timestamp but whose declared kind is
 *  `date` — read back as an ISO instant so comparisons and formatting behave
 *  like every other adapter's dates. */
const INSTANT_FIELDS = new Set(['last_updated_utc', 'created_utc']);

/** A plain object, narrowed. Position payloads were parsed by the client's zod
 *  schemas on the way in, so the shape is known — this is the read-side
 *  narrowing, not a boundary assertion. */
function objectAt(value: unknown): Record<string, unknown> | undefined {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined;
}

function stringAt(value: unknown): string | null {
  return typeof value === 'string' && value !== '' ? value : null;
}

function isoOf(value: unknown): string | null {
  const ms = parseDealroomInstant(value);
  return ms === undefined ? null : new Date(ms).toISOString();
}

/**
 * The host of a URL, scheme and `www.` stripped — what `Website` reads and what
 * Dealroom's own `website_domain` search matches. `Website URL` keeps the URL
 * whole, so the two never have to agree on a spelling.
 */
function hostOf(value: unknown): string | null {
  const url = stringAt(value);
  if (url === null) return null;
  const withScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(url) ? url : `https://${url}`;
  try {
    return new URL(withScheme).hostname.replace(/^www\./, '') || null;
  } catch {
    return null;
  }
}

/** The logo Dealroom serves at the one size worth surfacing. */
function logoUrl(data: Record<string, unknown>): string | null {
  return stringAt(objectAt(data['images'])?.['100x100']);
}

/**
 * The headquarters city or country. Dealroom carries a list of locations and
 * flags one as the headquarters; where nothing is flagged the first is the best
 * answer available, which beats reading null off a record that has a location.
 */
function headquarters(data: Record<string, unknown>, part: 'city' | 'country'): string | null {
  const raw = data['hq_locations'];
  const locations = (Array.isArray(raw) ? raw : [])
    .map(objectAt)
    .filter((entry): entry is Record<string, unknown> => entry !== undefined);
  const chosen = locations.find((entry) => entry['is_headquarters'] === true) ?? locations[0];
  if (chosen === undefined) return null;
  return stringAt(objectAt(chosen[part])?.['name']);
}

/** A round's own company terms, and the terms a walk found it by. */
function withMatched(own: unknown, data: Record<string, unknown>, fieldId: string): string[] {
  const matched: unknown = objectAt(data[MATCHED_KEY])?.[fieldId];
  const found = Array.isArray(matched) ? matched.filter((t): t is string => typeof t === 'string') : [];
  const names = Array.isArray(own) ? own.filter((t): t is string => typeof t === 'string') : [];
  return [...new Set([...names, ...found])];
}

/** The cities and countries of a company's locations, by name: the vocabulary
 *  Dealroom's location filter takes. */
function locationNames(company: Record<string, unknown>): string[] {
  const raw = company['hq_locations'];
  const names = (Array.isArray(raw) ? raw : []).flatMap((entry) => {
    const location = objectAt(entry);
    return [stringAt(objectAt(location?.['city'])?.['name']), stringAt(objectAt(location?.['country'])?.['name'])];
  });
  return [...new Set(names.filter((name): name is string => name !== null))];
}

/** A round's date. Dealroom records the year and the month and no day, so every
 *  round in a month reads as the first of it — the field's description says so
 *  rather than the value pretending to a precision it has not got. */
function roundDate(data: Record<string, unknown>): string | null {
  const year = data['year'];
  if (typeof year !== 'number') return null;
  const month = data['month'];
  const index = typeof month === 'number' && month >= 1 && month <= 12 ? month - 1 : 0;
  return new Date(Date.UTC(year, index, 1)).toISOString();
}

/** The fields Dealroom does not carry literally — a logo buried in a size map,
 *  a location flagged inside a list, a taxonomy spelled as objects, and the
 *  round date Dealroom splits across two columns. */
function computedField(
  typeId: string,
  fieldId: string,
  data: Record<string, unknown>,
): unknown | undefined {
  if (fieldId === 'logoUrl') return logoUrl(data);
  if (fieldId === 'website') return hostOf(data['website_url']);
  if (fieldId === 'hqCity') return headquarters(data, 'city');
  if (fieldId === 'hqCountry') return headquarters(data, 'country');
  if (LABEL_FIELDS.has(fieldId)) return labelsOf(data[fieldId] as DealroomLabelList);
  if (INSTANT_FIELDS.has(fieldId)) return isoOf(data[fieldId]);
  if (typeId === DEALROOM_FUNDING_ROUND_TYPE_ID && fieldId === 'date') return roundDate(data);
  if (typeId === DEALROOM_FUNDING_ROUND_TYPE_ID && fieldId === DEALROOM_COMPANY_INDUSTRIES_FIELD_ID) {
    return withMatched(labelsOf(objectAt(data['company'])?.['industries'] as DealroomLabelList), data, fieldId);
  }
  if (typeId === DEALROOM_FUNDING_ROUND_TYPE_ID && fieldId === DEALROOM_COMPANY_LOCATIONS_FIELD_ID) {
    return withMatched(locationNames(objectAt(data['company']) ?? {}), data, fieldId);
  }
  if (typeId === DEALROOM_FUND_TYPE_ID && fieldId === 'date') {
    return isoOf(data['date_utc']) ?? isoOf(data['date']) ?? stringAt(data['date']);
  }
  return undefined;
}

/** A round's fields as an arrival's landing carries them: the round as
 *  Dealroom sent it, which its edges read (`Company` its `company`,
 *  `Investors` its `investors`), and over it the names a program reads them
 *  by and the ids a filter may name, for the host to judge a listen's WHERE. */
export function roundFields(round: DealroomFundingRound): Record<string, unknown> {
  const data: Record<string, unknown> = { ...round };
  const fields = describeDealroomType(DEALROOM_FUNDING_ROUND_TYPE_ID)?.fields ?? [];
  const named = Object.fromEntries(
    fields.flatMap((field) => {
      const value = computedField(DEALROOM_FUNDING_ROUND_TYPE_ID, field.fieldId, data) ?? data[field.fieldId] ?? null;
      return [[field.displayName, value], [field.fieldId, value]];
    }),
  );
  return { ...data, ...named };
}

export class DealroomAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = DEALROOM_ADAPTER_TYPE;
  readonly supportedTriggers = DEALROOM_MANIFEST.supportedTriggers;

  /** `client` hands back a credentialed client per call — the module's from
   *  its context, a test's a fake — and throws, naming why, when there is no
   *  usable credential. */
  constructor(private readonly client: DealroomClientSource) {
    super();
  }

  // ── 1. Schema introspection ────────────────────────────────────────────

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return dealroomEntryPoints();
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    if (typeRef === ADAPTER_META_TYPE_ID || typeRef === DEALROOM_DATABASE_TYPE_ID) {
      return DEALROOM_DATABASE_DESCRIPTOR;
    }
    return describeDealroomType(await this.resolveTypeRef(typeRef));
  }

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    return uniformWalk({
      adapterType: DEALROOM_ADAPTER_TYPE,
      at: position,
      root: DEALROOM_ROOT,
      describe: (typeId) => this.describe(typeId),
    });
  }

  // ── 2. Field-level access ──────────────────────────────────────────────

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    if (input.position.adapterType !== DEALROOM_ADAPTER_TYPE) {
      throw new Error(
        `DealroomAdapter.getFieldValue received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    const fieldId = await this.resolveFieldId(input.position, input.fieldId);
    const data = (positionData(input.position) ?? {}) as Record<string, unknown>;
    const typeId = TYPE_ID_BY_DISPLAY_NAME[input.position.recordType ?? ''] ?? '';

    const computed = computedField(typeId, fieldId, data);
    if (computed !== undefined) return computed;
    return data[fieldId] ?? null;
  }

  // ── 3. Traversal ───────────────────────────────────────────────────────

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.position.adapterType !== DEALROOM_ADAPTER_TYPE) {
      throw new Error(
        `DealroomAdapter.getRelated received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    if (input.direction !== 'outgoing') return [];

    // The root's collection names cross VERBATIM (a meta position carries no
    // type to resolve an edge against), so match them before the per-type edge
    // resolver, which would drift on the typeless meta position.
    if (input.position.recordType === META_RECORD_TYPE) return this.rootCollection(input);

    const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
    const data = (positionData(input.position) ?? {}) as Record<string, unknown>;
    const parentId = recordIdOf(data);
    const cap = limitWithoutOrder(input, SUB_RESOURCE);
    const teamCap = limitWithoutOrder(input, TEAM_SUB_RESOURCE);

    switch (edgeId) {
      case DEALROOM_COMPANY_ROUNDS_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const rounds = await pageThrough(
          (page) => client.listCompanyFundingRounds(parentId, page),
          cap,
        );
        return rounds.map((round) => fundingRoundPosition(round));
      }
      case DEALROOM_COMPANY_INVESTORS_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const investors = await pageThrough(
          (page) => client.listCompanyInvestors(parentId, page),
          cap,
        );
        return investors.map(investorPosition);
      }
      case DEALROOM_COMPANY_TEAM_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const roles = teamRequestFromWhere(input.where);
        const members = await pageThrough(
          (page) => client.listCompanyTeam(parentId, { ...page, ...roles }),
          teamCap,
        );
        return members.map((member) => teamMemberPosition(parentId, member));
      }
      case DEALROOM_COMPANY_SIMILAR_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const similar = await pageThrough(
          (page) => client.listSimilarCompanies(parentId, page),
          cap,
        );
        return similar.map(companyPosition);
      }
      case DEALROOM_INVESTOR_INVESTMENTS_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const companies = await pageThrough(
          (page) => client.listInvestorInvestments(parentId, page),
          cap,
        );
        return companies.map(companyPosition);
      }
      case DEALROOM_INVESTOR_ROUNDS_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const rounds = await pageThrough(
          (page) => client.listInvestorFundingRounds(parentId, page),
          cap,
        );
        return rounds.map((round) => fundingRoundPosition(round));
      }
      case DEALROOM_INVESTOR_CO_INVESTORS_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const investors = await pageThrough(
          (page) => client.listInvestorCoInvestors(parentId, page),
          cap,
        );
        return investors.map(investorPosition);
      }
      case DEALROOM_INVESTOR_FUNDS_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const funds = await pageThrough((page) => client.listInvestorFunds(parentId, page), cap);
        return funds.map((fund) => fundPosition(parentId, fund));
      }
      case DEALROOM_INVESTOR_TEAM_EDGE: {
        if (parentId === undefined) return [];
        const client = await this.client();
        const roles = teamRequestFromWhere(input.where);
        const members = await pageThrough(
          (page) => client.listInvestorTeam(parentId, { ...page, ...roles }),
          teamCap,
        );
        return members.map((member) => teamMemberPosition(parentId, member));
      }
      case DEALROOM_PERSON_COMPANIES_EDGE: {
        // The one many-edge with no endpoint behind it — the affiliations ride
        // the person's own record, so there is nothing to fetch or page.
        const companies = objectAt(data['companies'])?.['items'];
        const items = Array.isArray(companies) ? companies : [];
        return bounded(items, cap)
          .map(objectAt)
          .filter((entry): entry is Record<string, unknown> => entry !== undefined)
          .map(companyPosition);
      }
      case DEALROOM_TEAM_MEMBER_PERSON_EDGE: {
        // The membership's own id IS the person's, and the composite this node
        // carries keeps the pair apart — so the person is fetched by the half
        // of the pair that names them.
        const personId = decodePairId(positionRecordId(input.position) ?? '')?.childId;
        if (personId === undefined) return [];
        const client = await this.client();
        return [personPosition(await client.getPerson(personId))];
      }
      case DEALROOM_ROUND_COMPANY_EDGE: {
        const company = objectAt(data['company']);
        return company === undefined ? [] : [companyPosition(company)];
      }
      case DEALROOM_ROUND_INVESTORS_EDGE: {
        const roundId = parentId;
        if (roundId === undefined) return [];
        const raw = data['investors'];
        const items = Array.isArray(raw) ? raw : [];
        return bounded(items, cap)
          .map(objectAt)
          .filter((entry): entry is Record<string, unknown> => entry !== undefined)
          .map((investor) => roundInvestorPosition(roundId, investor));
      }
      case DEALROOM_ROUND_INVESTOR_INVESTOR_EDGE: {
        const investorId = decodePairId(positionRecordId(input.position) ?? '')?.childId;
        if (investorId === undefined) return [];
        const client = await this.client();
        return [investorPosition(await client.getInvestor(investorId))];
      }
      default:
        return [];
    }
  }

  /**
   * The meta root's collections. Each is one of Dealroom's four searches: the
   * WHERE reaches its filter body, the ORDER BY its `sort` and the LIMIT its
   * `limit`. What is not pushable is left to the engine, so the result is exact
   * regardless of how much travelled — only the amount fetched changes.
   */
  private async rootCollection(input: GetRelatedInput): Promise<RelatedResult[]> {
    const client = await this.client();
    switch (input.fieldId) {
      case DEALROOM_COMPANIES_COLLECTION: {
        const rows = await this.searchAll(DEALROOM_COMPANY_TYPE_ID, input, (request) =>
          client.searchCompanies(request),
        );
        return rows.map(companyPosition);
      }
      case DEALROOM_INVESTORS_COLLECTION: {
        const rows = await this.searchAll(DEALROOM_INVESTOR_TYPE_ID, input, (request) =>
          client.searchInvestors(request),
        );
        return rows.map(investorPosition);
      }
      case DEALROOM_PEOPLE_COLLECTION: {
        const rows = await this.searchAll(DEALROOM_PERSON_TYPE_ID, input, (request) =>
          client.searchPeople(request),
        );
        return rows.map(personPosition);
      }
      case DEALROOM_FUNDING_ROUNDS_COLLECTION: {
        const found = await this.roundsByAskedTerms(input, (request) => client.searchFundingRounds(request));
        return found.map(({ round, matched }) => fundingRoundPosition(round, matched));
      }
      default:
        return [];
    }
  }

  /**
   * The rounds a root walk finds, each with the company terms it was found by.
   * Only Dealroom can judge a term (`"Europe"` is in its vocabulary, never in a
   * round's own list), and the engine judges the WHERE again over what comes
   * back, so each round carries the terms Dealroom matched it by. A conjunct
   * of several terms (an OR) is asked one term at a time, so a round carries
   * only the terms that matched it.
   */
  private async roundsByAskedTerms(
    input: GetRelatedInput,
    fetchPage: (request: DealroomSearchRequest) => Promise<DealroomPage<DealroomFundingRound>>,
  ): Promise<{ round: DealroomFundingRound; matched: MatchedTerms }[]> {
    const asked = askedCompanyTerms(input.where);
    const keys = asked.map((a) => a.key);
    const twice = keys.find((key, i) => keys.indexOf(key) !== i);
    if (twice !== undefined) {
      const field = asked.find((a) => a.key === twice)?.fieldId === DEALROOM_COMPANY_INDUSTRIES_FIELD_ID ? DEALROOM_COMPANY_INDUSTRIES_FIELD : DEALROOM_COMPANY_LOCATIONS_FIELD;
      throw new Error(`Dealroom matches a round's ${field} by any of its terms, never by all: write one List.includes (or an OR of them) on '${field}' in a walk of ${DEALROOM_FUNDING_ROUNDS_COLLECTION}`);
    }
    // Every combination of one term per conjunct, each one search.
    let variants: { key: AskedTerms['key']; fieldId: AskedTerms['fieldId']; term: string }[][] = [[]];
    for (const a of asked) variants = variants.flatMap((v) => a.terms.map((term) => [...v, { key: a.key, fieldId: a.fieldId, term }]));
    const found = new Map<string, { round: DealroomFundingRound; matched: MatchedTerms }>();
    for (const variant of variants) {
      const must: DealroomMustFilters = Object.fromEntries(variant.map((v) => [v.key, [v.term]]));
      for (const round of await this.searchAll(DEALROOM_FUNDING_ROUND_TYPE_ID, input, fetchPage, must)) {
        const id = recordIdOf({ ...round }) ?? '';
        const entry = found.get(id) ?? { round, matched: {} };
        for (const v of variant) entry.matched[v.fieldId] = [...new Set([...(entry.matched[v.fieldId] ?? []), v.term])];
        found.set(id, entry);
      }
    }
    return [...found.values()];
  }

  /**
   * Walk one of the searches to its end, a page at a time (`searchPage`).
   * Paging past 10,000 rows throws from the client rather than returning a
   * prefix.
   */
  private async searchAll<T>(
    typeId: string,
    input: GetRelatedInput,
    fetchPage: (request: DealroomSearchRequest) => Promise<DealroomPage<T>>,
    /** Terms keys asked in place of the WHERE's own. */
    must: DealroomMustFilters = {},
  ): Promise<T[]> {
    const rows: T[] = [];
    for (let offset: number | undefined = 0; offset !== undefined; ) {
      const page: SearchPage<T> = await this.searchPage(typeId, input, fetchPage, { offset, must });
      rows.push(...page.rows);
      offset = page.nextOffset;
    }
    return rows;
  }

  /**
   * One page of a search, from the row at `offset`, in the order the hop
   * asked for, else in the collection's natural order (newest first). The
   * hop's LIMIT rides along only when its ORDER BY did — a limit taken
   * without the sort it came with answers a different question
   * (`GetRelatedInput.limit`) — and only when the search answered the whole
   * WHERE exactly: the first n of a looser search can hold fewer than n of
   * the rows the engine keeps. `nextOffset` is where the next page starts,
   * absent on the last.
   */
  private async searchPage<T>(
    typeId: string,
    input: GetRelatedInput,
    fetchPage: (request: DealroomSearchRequest) => Promise<DealroomPage<T>>,
    at: { offset: number; must?: DealroomMustFilters },
  ): Promise<SearchPage<T>> {
    const where = searchFromWhere(typeId, input.where);
    const base = { ...where, must: { ...where.must, ...at.must } };
    const sort = sortFromOrderBy(typeId, input.orderBy ?? { fieldId: DEALROOM_NATURAL_ORDER.field, direction: DEALROOM_NATURAL_ORDER.direction });
    const cap = orderIsPushable(typeId, input.orderBy) && appliesWhereExactly(typeId, input.where) ? input.limit : undefined;
    const fields = DEALROOM_SEARCH_FIELDS[typeId];
    const size = cap === undefined ? DEALROOM_MAX_LIMIT : Math.min(DEALROOM_MAX_LIMIT, cap - at.offset);
    if (size <= 0) return { rows: [] };
    const page = await fetchPage({
      ...base,
      ...(fields !== undefined ? { fields } : {}),
      ...(sort !== undefined ? { sort } : {}),
      limit: size,
      offset: at.offset,
    });
    const rows = page.items.slice(0, size);
    const read = at.offset + rows.length;
    const last = rows.length < size || (page.total > 0 && read >= page.total) || (cap !== undefined && read >= cap);
    return { rows, ...(last ? {} : { nextOffset: read }) };
  }

  /**
   * One page of a walk. A search of `Companies`, `Investors` or `People` is
   * paged through the engine in the order the hop asked for, else newest
   * first, as each declares, so a walk the engine limits stops once it has
   * kept enough. A LIMIT is taken only as `searchPage` takes it. The cursor
   * is the next row's offset. Every other walk is answered whole, as one
   * page.
   */
  async iterateRelatedPage(input: GetRelatedInput, cursor?: unknown): Promise<RelatedPage> {
    if (input.position.recordType !== META_RECORD_TYPE || input.direction !== 'outgoing') {
      return { items: await this.getRelated(input) };
    }
    const offset = pageOffset(cursor);
    const client = await this.client();
    switch (input.fieldId) {
      case DEALROOM_COMPANIES_COLLECTION:
        return pageOf(await this.searchPage(DEALROOM_COMPANY_TYPE_ID, input, (request) => client.searchCompanies(request), { offset }), companyPosition);
      case DEALROOM_INVESTORS_COLLECTION:
        return pageOf(await this.searchPage(DEALROOM_INVESTOR_TYPE_ID, input, (request) => client.searchInvestors(request), { offset }), investorPosition);
      case DEALROOM_PEOPLE_COLLECTION:
        return pageOf(await this.searchPage(DEALROOM_PERSON_TYPE_ID, input, (request) => client.searchPeople(request), { offset }), personPosition);
      default:
        return { items: await this.getRelated(input) };
    }
  }

  // ── 4. Read-back by id ─────────────────────────────────────────────────

  async readRecord(input: ReadInput): Promise<Record<string, unknown> | null> {
    const typeId = await this.resolveTypeRef(input.recordType);
    const client = await this.client();
    try {
      switch (typeId) {
        case DEALROOM_COMPANY_TYPE_ID:
          return { ...(await client.getCompany(input.externalId)) };
        case DEALROOM_INVESTOR_TYPE_ID:
          return { ...(await client.getInvestor(input.externalId)) };
        case DEALROOM_PERSON_TYPE_ID:
          return { ...(await client.getPerson(input.externalId)) };
        default:
          // Rounds, memberships, participations and funds have no fetch-by-id
          // behind them — nothing to read back.
          return null;
      }
    } catch (error) {
      if (error instanceof DealroomApiError && error.status === 404) return null;
      throw error;
    }
  }
}

// ── Position minting ────────────────────────────────────────────────────────
// Every Dealroom node has a durable id, so every position is STABLE. A
// membership and a round's participation carry a COMPOSITE id (parent + child)
// because the id the API gives them is the child's — two companies sharing a
// founder would otherwise mint one node for two different positions.

function recordIdOf(data: Record<string, unknown>): string | undefined {
  const id = data['id'];
  if (typeof id === 'number' && Number.isFinite(id)) return String(id);
  return typeof id === 'string' && id !== '' ? id : undefined;
}

function position(
  recordType: string,
  recordId: string,
  data: Record<string, unknown>,
): RelatedResult {
  return {
    position: makeStablePosition({
      adapterType: DEALROOM_ADAPTER_TYPE,
      recordType,
      recordId,
      data,
    }),
  };
}

function companyPosition(company: DealroomCompany | Record<string, unknown>): RelatedResult {
  const data = { ...company };
  return position(DEALROOM_COMPANY_DISPLAY_NAME, recordIdOf(data) ?? '', data);
}

function investorPosition(investor: DealroomInvestor | Record<string, unknown>): RelatedResult {
  const data = { ...investor };
  return position(DEALROOM_INVESTOR_DISPLAY_NAME, recordIdOf(data) ?? '', data);
}

function personPosition(person: DealroomPerson): RelatedResult {
  const data = { ...person };
  return position(DEALROOM_PERSON_DISPLAY_NAME, recordIdOf(data) ?? '', data);
}

/** The company terms a walk found a round by, by field id. */
type MatchedTerms = Partial<Record<AskedTerms['fieldId'], string[]>>;

/** Where a walked round keeps the terms it was found by. */
const MATCHED_KEY = '__matchedTerms';

function fundingRoundPosition(round: DealroomFundingRound, matched: MatchedTerms = {}): RelatedResult {
  const data = { ...round, ...(Object.keys(matched).length > 0 ? { [MATCHED_KEY]: matched } : {}) };
  return position(DEALROOM_FUNDING_ROUND_DISPLAY_NAME, recordIdOf(data) ?? '', data);
}

function teamMemberPosition(parentId: string, member: DealroomTeamMember): RelatedResult {
  const data = { ...member };
  return position(
    DEALROOM_TEAM_MEMBER_DISPLAY_NAME,
    encodePairId({ parentId, childId: recordIdOf(data) ?? '' }),
    data,
  );
}

function roundInvestorPosition(
  roundId: string,
  investor: DealroomRoundInvestor | Record<string, unknown>,
): RelatedResult {
  const data = { ...investor };
  return position(
    DEALROOM_ROUND_INVESTOR_DISPLAY_NAME,
    encodePairId({ parentId: roundId, childId: recordIdOf(data) ?? '' }),
    data,
  );
}

function fundPosition(investorId: string, fund: DealroomFund): RelatedResult {
  const data = { ...fund };
  return position(
    DEALROOM_FUND_DISPLAY_NAME,
    encodePairId({ parentId: investorId, childId: recordIdOf(data) ?? '' }),
    data,
  );
}

// ── Paging ──────────────────────────────────────────────────────────────────

/** One page of a search: its rows, and where the next starts (none on the last). */
type SearchPage<T> = { rows: T[]; nextOffset?: number };

/** The row an `iterateRelatedPage` cursor names: the offset this adapter
 *  minted, none on the first page. Anything else did not come from here. */
function pageOffset(cursor: unknown): number {
  if (cursor === undefined || cursor === null) return 0;
  if (typeof cursor === 'number' && Number.isInteger(cursor) && cursor >= 0) return cursor;
  throw new Error(`DealroomAdapter.iterateRelatedPage: unrecognised page cursor ${JSON.stringify(cursor)}.`);
}

function pageOf<T>(page: SearchPage<T>, position: (row: T) => RelatedResult): RelatedPage {
  return { items: page.rows.map(position), ...(page.nextOffset !== undefined ? { nextCursor: page.nextOffset } : {}) };
}

function bounded<T>(rows: T[], limit: number | undefined): T[] {
  return limit !== undefined && limit >= 0 ? rows.slice(0, limit) : rows;
}

/**
 * The LIMIT a sub-resource fetch may take, per the contract on
 * `GetRelatedInput.limit`: a limit only travels alongside the sort it came with,
 * and Dealroom's sub-resources take no sort at all. Nor do they take a WHERE,
 * a team's role flags aside. A hop that
 * asked for an order or a filter therefore fetches the whole list and lets the
 * engine filter, sort and slice it.
 */
function limitWithoutOrder(input: GetRelatedInput, fetch: typeof SUB_RESOURCE | typeof TEAM_SUB_RESOURCE): number | undefined {
  return input.orderBy === undefined && appliesWhereExactly(fetch, input.where) ? input.limit : undefined;
}

/**
 * Walk a paged Dealroom sub-resource. The envelope carries a `total`, so the
 * walk stops when it has that many — and a SHORT page ends it too, which is the
 * belt to the total's braces. A hop's LIMIT stops it earlier.
 */
async function pageThrough<T>(
  fetchPage: (request: DealroomSubResourceRequest) => Promise<DealroomPage<T>>,
  limit: number | undefined,
): Promise<T[]> {
  const rows: T[] = [];
  for (let offset = 0; ; offset += DEALROOM_MAX_LIMIT) {
    const size =
      limit === undefined ? DEALROOM_MAX_LIMIT : Math.min(DEALROOM_MAX_LIMIT, limit - rows.length);
    if (size <= 0) break;
    const page = await fetchPage({ limit: size, offset });
    rows.push(...page.items);
    if (page.items.length < size) break;
    if (page.total > 0 && rows.length >= page.total) break;
  }
  return bounded(rows, limit);
}
