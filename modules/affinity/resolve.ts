// Affinity TG adapter — entity resolution. Two stages, lowest-cost first
// (mirrors the Airtable adapter):
//   1. Bridge — surface any linked_object already mapping this record type.
//   2. Natural-key search. A rule decides when it can: an organisation by its
//      domain or its exact workspace name, a person by email or exact full
//      name; that one record is the answer. Otherwise every record the name
//      search found is a candidate, and the module chooses none: the type's
//      fuzzy key on the name (schema_catalog's `uniquenessConstraints`) sends
//      them to the engine's judge. No candidate and the engine creates.
//
// Each candidate's data is the record as Affinity holds it (its handle's
// `@old`), plus what a judge needs to tell candidates apart: whether an
// organisation is a global record, and a person's employers.

import type { AffinityOperations, PersonMatch } from './operations';
import type { OrganisationMatch } from './common';
import type {
  ResolveEntityInput,
  ResolveEntityResult,
  LinkedObjectCandidate,
} from 'movement-engine/public/adapter';

import { AFFINITY_ADAPTER_TYPE, listEntityKind, type DecodedTypeId } from './types';
import { AFFINITY_LIST_ENTRIES_EDGE, AFFINITY_LIST_NAME_FIELD } from './schema_catalog';
import { logger } from 'movement-engine/public/log';
import { isAdapterCallCeilingExceeded } from 'movement-engine/public/adapter-support';
import { readOrgBuiltins, readPersonBuiltins } from './shared';

export async function resolveEntity(input: {
  operations: AffinityOperations;
  /** The structured id the adapter recovered from the recordType NAME via its
   *  cache; undefined for an unknown type (drift). */
  decoded: DecodedTypeId | undefined;
  resolve: ResolveEntityInput;
}): Promise<ResolveEntityResult> {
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
      },
    ],
  };
}

async function resolveOrganization(input: {
  operations: AffinityOperations;
  resolve: ResolveEntityInput;
}): Promise<ResolveEntityResult> {
  const { name, domain } = readOrgBuiltins(input.resolve.record);
  if (!name && !domain) return { candidates: [] };

  let match: OrganisationMatch;
  try {
    match = await input.operations.matchOrganisation({ name: name ?? '', domain: domain ?? null });
  } catch (err) {
    if (isAdapterCallCeilingExceeded(err)) throw err;
    logger.warn('[AffinityAdapter.resolveOrganization] match failed', {
      error: err instanceof Error ? err.message : String(err),
    });
    return { candidates: [] };
  }
  const organisations = match.kind === 'decided' ? [match.organisation] : match.organisations;
  // Keyed by display name as `readOrganization` keys it, plus `Global`.
  return {
    candidates: organisations.map((org) => ({
      adapterType: AFFINITY_ADAPTER_TYPE,
      externalId: String(org.id),
      data: {
        Name: org.name ?? null,
        Domain: org.domain ?? null,
        Domains: org.domains ?? null,
        Global: !!org.global,
      },
    })),
  };
}

async function resolvePerson(input: {
  operations: AffinityOperations;
  resolve: ResolveEntityInput;
}): Promise<ResolveEntityResult> {
  const { name, email } = readPersonBuiltins(input.resolve.record);
  if (!name && !email) return { candidates: [] };

  let match: PersonMatch;
  try {
    match = await input.operations.matchPerson({ name: name ?? '', email: email ?? null });
  } catch (err) {
    if (isAdapterCallCeilingExceeded(err)) throw err;
    logger.warn('[AffinityAdapter.resolvePerson] match failed', {
      error: err instanceof Error ? err.message : String(err),
    });
    return { candidates: [] };
  }
  const people = match.kind === 'decided' ? [match.person] : match.people;
  // Keyed by display name as `readPerson` keys it, plus `Organization ids`.
  return {
    candidates: people.map((person) => ({
      adapterType: AFFINITY_ADAPTER_TYPE,
      externalId: String(person.id),
      data: {
        'First name': person.first_name ?? null,
        'Last name': person.last_name ?? null,
        'Full name': [person.first_name, person.last_name].filter(Boolean).join(' ') || null,
        Email: person.primary_email ?? null,
        Emails: person.emails ?? null,
        'Organization ids': person.organization_ids ?? [],
      },
    })),
  };
}
