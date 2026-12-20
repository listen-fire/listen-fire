// Affinity TG adapter — entity resolution. Lowest-cost first:
//   1. Bridge — surface any linked_object already mapping this record type.
//   2. The module's own rules: an organisation by the domain it holds, then its
//      exact workspace name; a person by an email they hold, then the exact full
//      name (`findMatchingOrganisation` / `findMatchingPerson`). A hit is the
//      one candidate, marked `exact: true`, which the engine takes without the
//      judge.
//   3. No hit and a `unique by` entry marked FUZZY: the near records, workspace
//      first, at most `judgeCandidates`, each `exact: false`, so the engine
//      asks the judge. No hit and no FUZZY entry yields no candidate and the
//      engine creates.
//
// A `unique by` may name only what Affinity can search (see `searchableFields`);
// any other key fails the write by name before a request is sent.

import type { AffinityOperations } from './operations';
import type {
  ResolveEntityInput,
  ResolveEntityResult,
  ResolveCandidate,
  LinkedObjectCandidate,
} from 'movement-engine/public/adapter';

import { AFFINITY_ADAPTER_TYPE, listEntityKind, type DecodedTypeId } from './types';
import { AFFINITY_LIST_ENTRIES_EDGE, AFFINITY_LIST_NAME_FIELD } from './schema_catalog';
import { logger } from 'movement-engine/public/log';
import { readOrgBuiltins, readPersonBuiltins } from './shared';
import { AffinityAmbiguousMatch, AffinityUnsearchableKey, type AffinityOrganisation } from './common';
import type { AffinityPersonRecord } from './operations';
import { endsTheCall } from './api_client';

export async function resolveEntity(input: {
  operations: AffinityOperations;
  /** The structured id the adapter recovered from the recordType NAME via its
   *  cache; undefined for an unknown type (drift). */
  decoded: DecodedTypeId | undefined;
  resolve: ResolveEntityInput;
  /** The most near records a FUZZY write sends to the judge; asked only when one does. */
  judgeCandidates: () => number;
}): Promise<ResolveEntityResult> {
  if (input.decoded?.entity === 'organization' || input.decoded?.entity === 'person') {
    refuseUnsearchableKeys(input.decoded.entity, input.resolve.constraints);
  }
  // The bridge matches on `resolve.recordType` — the NATURAL type name, the
  // same currency the persisted `external_object_type` label carries now.
  const bridge = resolveByBridge(input.resolve);
  if (bridge) return bridge;

  if (!input.decoded) return { candidates: [] };

  if (input.decoded.entity === 'organization') {
    return resolveOrganization(input);
  }
  if (input.decoded.entity === 'person') {
    return resolvePerson(input);
  }
  if (input.decoded.entity === 'list-entry') {
    return resolveListEntry({ ...input, decoded: input.decoded });
  }
  // note / file have no independent identity to resolve — they attach to a
  // parent, and re-asserting one appends. The engine creates them
  // unconditionally.
  return { candidates: [] };
}

/**
 * A list entry's identity is the pair (the record, the list) — the same pair
 * Affinity itself enforces, since a record sits on a list once. Finding it here
 * is what makes a re-asserted membership an UPDATE: the engine then reads the
 * entry back and applies the authored modifiers against what is on it, instead
 * of handing the adapter a create whose values had nowhere to be compared.
 *
 * The record arrives folded into the resolve record under the edge the write
 * came through; the list is already pinned on the decoded type by the time this
 * runs (the adapter narrows the membership collection by the write's
 * `listName`). Either one missing means we cannot name a membership at all, so
 * there is nothing to match and the write creates.
 */
async function resolveListEntry(input: {
  operations: AffinityOperations;
  decoded: DecodedTypeId;
  resolve: ResolveEntityInput;
}): Promise<ResolveEntityResult> {
  const { listId, listName } = input.decoded;
  if (listId == null) return { candidates: [] };

  const entityType = listEntityKind(input.decoded.listType);
  if (entityType !== 'organization' && entityType !== 'person') return { candidates: [] };

  const parent = input.resolve.record[AFFINITY_LIST_ENTRIES_EDGE];
  const entityId = Number((parent as { id?: unknown } | undefined)?.id);
  // A REHEARSED parent carries a synthetic handle, not an Affinity id: nothing
  // to look a membership up by.
  if (!Number.isInteger(entityId)) return { candidates: [] };

  const existingId = await input.operations.getClient().getExistingListEntryId({
    list: { id: listId },
    entityId,
    entityType,
  });
  if (!existingId) return { candidates: [] };

  return {
    candidates: [
      {
        adapterType: AFFINITY_ADAPTER_TYPE,
        externalId: String(existingId),
        data: {
          [AFFINITY_LIST_ENTRIES_EDGE]: { id: String(entityId) },
          ...(listName !== undefined ? { [AFFINITY_LIST_NAME_FIELD]: listName } : {}),
        },
      },
    ],
  };
}

/** The fields of `unique by`, as authored, that each type's search covers. */
const searchableFields = {
  organization: ['Domain', 'Name'],
  person: ['Email', 'First name', 'Last name'],
} as const;

function refuseUnsearchableKeys(entity: keyof typeof searchableFields, constraints: ResolveEntityInput['constraints']): void {
  const searchable: readonly string[] = searchableFields[entity];
  for (const branch of constraints.any) {
    for (const { field } of branch.all) {
      if (!searchable.includes(field)) throw new AffinityUnsearchableKey(field);
    }
  }
}

const writesFuzzy = (constraints: ResolveEntityInput['constraints']): boolean =>
  constraints.any.some((branch) => branch.all.some((entry) => entry.fuzzy === true));

function resolveByBridge(resolve: ResolveEntityInput): ResolveEntityResult | null {
  if (resolve.candidates.length === 0) return null;
  const matching = resolve.candidates
    .filter((c: LinkedObjectCandidate) => c.external_object_type === resolve.recordType)
    .sort(
      (a, b) =>
        new Date(b.created_at ?? 0).getTime() - new Date(a.created_at ?? 0).getTime(),
    );
  if (matching.length === 0) return null;
  return {
    candidates: [
      {
        adapterType: AFFINITY_ADAPTER_TYPE,
        externalId: matching[0].external_id,
        data: {},
        exact: true,
      },
    ],
  };
}

async function resolveOrganization(input: {
  operations: AffinityOperations;
  resolve: ResolveEntityInput;
  judgeCandidates: () => number;
}): Promise<ResolveEntityResult> {
  const { name, domain } = readOrgBuiltins(input.resolve.record);
  if (!name && !domain) return { candidates: [] };

  let match: Awaited<ReturnType<AffinityOperations['findMatchingOrganisation']>> = null;
  try {
    match = await input.operations.findMatchingOrganisation({
      name: name ?? '',
      domain: domain ?? null,
    });
  } catch (err) {
    // A name more than one record has fails the run; finding nothing would
    // let the write create a record of a name that is already there.
    if (endsTheCall(err) || err instanceof AffinityAmbiguousMatch) throw err;
    logger.warn('[AffinityAdapter.resolveOrganization] match failed', {
      error: err instanceof Error ? err.message : String(err),
    });
    return { candidates: [] };
  }
  if (!match) {
    if (!writesFuzzy(input.resolve.constraints)) return { candidates: [] };
    const near = await input.operations.findNearOrganisations({ name: name ?? '', limit: input.judgeCandidates() });
    return { candidates: near.map((org) => organisationCandidate(org, false)) };
  }
  return { candidates: [organisationCandidate(match, true)] };
}

/** The organisation as Affinity holds it — the record a write found, which its
 *  handle's `@old` and a target WHERE read — keyed by display name as
 *  `readOrganization` keys it. `Global` tells the judge a record is from
 *  Affinity's shared directory. Nothing compares these values to what the write
 *  asserted: the rules, or the judge, decided. */
function organisationCandidate(org: AffinityOrganisation, exact: boolean): ResolveCandidate {
  return {
    adapterType: AFFINITY_ADAPTER_TYPE,
    externalId: String(org.id),
    data: {
      Name: org.name ?? null,
      Domain: org.domain ?? null,
      Domains: org.domains ?? null,
      Global: org.global ?? false,
    },
    exact,
  };
}

async function resolvePerson(input: {
  operations: AffinityOperations;
  resolve: ResolveEntityInput;
  judgeCandidates: () => number;
}): Promise<ResolveEntityResult> {
  const { name, email } = readPersonBuiltins(input.resolve.record);
  if (!name && !email) return { candidates: [] };

  let match: Awaited<ReturnType<AffinityOperations['findMatchingPerson']>> = null;
  try {
    match = await input.operations.findMatchingPerson({
      name: name ?? '',
      email: email ?? null,
    });
  } catch (err) {
    // A name more than one record has fails the run; finding nothing would
    // let the write create a record of a name that is already there.
    if (endsTheCall(err) || err instanceof AffinityAmbiguousMatch) throw err;
    logger.warn('[AffinityAdapter.resolvePerson] match failed', {
      error: err instanceof Error ? err.message : String(err),
    });
    return { candidates: [] };
  }
  if (!match) {
    if (!writesFuzzy(input.resolve.constraints)) return { candidates: [] };
    const near = await input.operations.findNearPeople({ name: name ?? '', email: email ?? null, limit: input.judgeCandidates() });
    return { candidates: near.map((person) => personCandidate(person, false)) };
  }
  return { candidates: [personCandidate(match, true)] };
}

/** The person as Affinity holds it, keyed as `readPerson` keys it. */
function personCandidate(person: AffinityPersonRecord, exact: boolean): ResolveCandidate {
  const fullName = [person.first_name, person.last_name].filter(Boolean).join(' ') || null;
  return {
    adapterType: AFFINITY_ADAPTER_TYPE,
    externalId: String(person.id),
    data: {
      'First name': person.first_name ?? null,
      'Last name': person.last_name ?? null,
      'Full name': fullName,
      Email: person.primary_email ?? null,
      Emails: person.emails ?? null,
    },
    exact,
  };
}
