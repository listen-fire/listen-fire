
import type { ParentAssociation } from 'movement-engine/public/adapter';

import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { AffinityAPIClient, isDomainRefusal } from './api_client';
import {
  findMatchingOrganisation,
  findNearOrganisations,
  normalizeEmail,
  ownsEmail,
  plainName,
  splitNameByLastToken,
  theOneFitting,
  type AffinityOrganisation,
} from './common';
import { logger } from 'movement-engine/public/log';
import {
  attachPersonToOrganisation,
  type AffinityPersonRecord,
} from './employer_association';

export type { AffinityPersonRecord };

const holdsAnyEmail = (person: AffinityPersonRecord) =>
  Boolean(normalizeEmail(person.primary_email)) || (person.emails ?? []).some((candidate) => normalizeEmail(candidate));

/** What the write paths record about the decisions they made; the hosted
 *  pipeline passes its trace, the movement path a no-op. */
export interface OperationsTracer {
  add(key: string, value: unknown): void;
}

/** Affinity refusing a domain fails the write: the refused request wrote
 *  nothing, and writing the organisation without its domain would leave a
 *  record the program did not ask for. Any other error passes unchanged. */
function refusedDomainFailure(e: unknown): unknown {
  if (!isDomainRefusal(e)) return e;
  return new WriteNotAppliedError((e as Error).message, { status: 422, cause: e });
}

export class AffinityOperations {
  constructor(private client: AffinityAPIClient) {}

  getClient(): AffinityAPIClient {
    return this.client;
  }

  /** The organisation one of the module's rules finds, as fetched, or null. */
  async findMatchingOrganisation(query: { name: string; domain?: string | null }): Promise<AffinityOrganisation | null> {
    return findMatchingOrganisation(this.client, query);
  }

  /** The organisations near `name` for the judge, workspace first. */
  async findNearOrganisations(query: { name: string; limit: number }): Promise<AffinityOrganisation[]> {
    return findNearOrganisations(this.client, query);
  }

  /** The people near `name` for the judge, in Affinity's order, at most
   *  `limit`. Someone holding only addresses other than the written `email`
   *  is another person, as for the exact name rule. */
  async findNearPeople({ name, email, limit }: { name: string; email?: string | null; limit: number }): Promise<AffinityPersonRecord[]> {
    if (!name.trim()) return [];
    const people = await this.client.findManyPeople({ search: name });
    const another = (person: AffinityPersonRecord) => Boolean(normalizeEmail(email)) && holdsAnyEmail(person);
    return people.filter((person) => !another(person)).slice(0, limit);
  }

  /** The person one of the module's rules finds, as fetched, or null, and the
   *  write creates. The rules, in order: an email the person holds, primary or
   *  not, case and padding ignored; then the exact first name and last name,
   *  each compared on its own with case as written, padding and runs of
   *  white space ignored and an absent half empty, of a person who holds no
   *  email when the write carries one (a person whose emails all differ from
   *  the written one is someone else). More than one person fitting the name
   *  refuses the write. */
  async findMatchingPerson({
    name,
    email,
    firstName,
    lastName,
  }: {
    name: string;
    email?: string | null;
    /** The halves the write named, each compared on its own; absent, the one name is compared with the person's halves joined. */
    firstName?: string | null;
    lastName?: string | null;
  }): Promise<AffinityPersonRecord | null> {
    const found = (rule: 'email' | 'exact name' | null, person: AffinityPersonRecord | null) => {
      logger.info('[affinity.findMatchingPerson] decided', { rule, personId: person?.id ?? null });
      return person;
    };
    const wanted = normalizeEmail(email);
    // A whitespace-only address normalizes away to nothing. Skipping the branch
    // matters: `normalizeEmail` returns null for BOTH sides, and a null===null
    // compare would "match" the first person who happens to have no email.
    if (wanted) {
      const holdsEmail = (person: AffinityPersonRecord) =>
        normalizeEmail(person.primary_email) === wanted || Boolean(person.emails?.some((candidate) => normalizeEmail(candidate) === wanted));
      const people = await this.client.findManyPeople({ search: wanted, exhaustive: true });
      const person = theOneFitting({
        fitting: people.filter(holdsEmail),
        isPrimary: (person) => normalizeEmail(person.primary_email) === wanted,
        describe: (person) => `id ${person.id} "${[person.first_name, person.last_name].filter(Boolean).join(' ')}" (email ${wanted})`,
        refusal: (count) => `${count} people in Affinity hold the email "${wanted}", so the write cannot tell which one to change. Merge them in Affinity.`,
      });
      if (person) return found('email', person);
    }

    const writtenName = plainName(name);
    if (!writtenName) return found(null, null);
    // Reached with an email only when nobody holds it, so a named person who
    // holds any email holds a different one.
    const holdsNoEmail = (person: AffinityPersonRecord) => !holdsAnyEmail(person);
    // An absent last name is an empty one, on either side: a person with a
    // first name alone is found again by it.
    const halves = firstName != null || lastName != null ? { first: plainName(firstName), last: plainName(lastName) } : undefined;
    const sameName = (person: AffinityPersonRecord) =>
      halves
        ? plainName(person.first_name) === halves.first && plainName(person.last_name) === halves.last
        : [plainName(person.first_name), plainName(person.last_name)].filter(Boolean).join(' ') === writtenName;
    const named = (person: AffinityPersonRecord) => sameName(person) && (!wanted || holdsNoEmail(person));
    // No early stop on the first page: a second person of that name further
    // on refuses.
    const people = await this.client.findManyPeople({ search: writtenName });
    const person = theOneFitting({
      fitting: people.filter(named),
      describe: (person) => `id ${person.id} "${[person.first_name, person.last_name].filter(Boolean).join(' ')}"`,
      refusal: (count) =>
        `${count} people in Affinity are named "${writtenName}", so the write cannot tell which one to change. ` +
        "Write the person's Email, and the write finds them by their email.",
    });
    return person ? found('exact name', person) : found(null, null);
  }

  /** The first/last pair Affinity's `POST /persons` demands. Either half the
   *  author named is the answer, the other left blank. One undivided name (a
   *  Person valued custom field written as a name) is split at its last
   *  token. Null means there is no name at all. */
  private personNameParts({
    name,
    firstName,
    lastName,
  }: {
    name: string;
    firstName?: string | null;
    lastName?: string | null;
  }): { firstName: string; lastName: string } | null {
    if (firstName || lastName) {
      return { firstName: firstName ?? '', lastName: lastName ?? '' };
    }
    const byLastToken = splitNameByLastToken(name);
    return byLastToken.firstName ? byLastToken : null;
  }

  async createPerson({
    name,
    firstName,
    lastName,
    email,
    orgId,
  }: {
    name: string;
    /** The author's own split, when the write named `First name`/`Last name`. */
    firstName?: string | null;
    lastName?: string | null;
    email?: string | null;
    orgId?: number;
  }): Promise<AffinityPersonRecord | null> {
    const parts = this.personNameParts({ name, firstName, lastName });
    if (!parts) {
      logger.warn('Skipping Affinity createPerson: no name to create a person from', { email });
      return null;
    }

    try {
      const person = await this.client.createPerson({
        firstName: parts.firstName,
        lastName: parts.lastName,
        email,
        orgId,
      });
      return person;
    } catch (e) {
      logger.error('Affinity createPerson API call failed', {
        name,
        firstName: parts.firstName,
        lastName: parts.lastName,
        email,
        orgId,
        error: e instanceof Error ? e.message : e,
      });
      throw e;
    }
  }

  async createOrUpdateOrganisation({
    searchQuery,
    tracer,
    affinityId,
  }: {
    searchQuery: { name: string; domain?: string | null };
    tracer: OperationsTracer;
    affinityId?: number;
  }): Promise<{ id: number; isNew: boolean }> {
    // First check if we already have an affinity ID, or find by name/domain
    const existingOrgId = affinityId
      ? affinityId
      : (await this.findMatchingOrganisation(searchQuery))?.id;

    tracer.add('foundExistingOrg', !!existingOrgId);

    let org: { id: number };
    if (existingOrgId) {
      org = { id: existingOrgId };
      tracer.add('orgAction', 'useExisting');

      // Check if we need to update the domain
      const existingOrg = await this.client.getOrganisationById(existingOrgId);
      // Affinity refuses a name or domain change on a global organization;
      // writing its fields and list entries is what adopts it.
      if (!existingOrg.domain && searchQuery.domain && !existingOrg.global) {
        tracer.add('orgSubAction', 'updateDomain');
        try {
          await this.client.updateOrganisation({
            id: existingOrgId,
            domain: searchQuery.domain,
          });
        } catch (e) {
          throw refusedDomainFailure(e);
        }
      }
    } else {
      tracer.add('orgAction', 'create');
      let newOrg;
      try {
        newOrg = await this.client.createOrganisation({
          name: searchQuery.name,
          domain: searchQuery.domain,
        });
      } catch (e) {
        throw refusedDomainFailure(e);
      }
      if (!newOrg) {
        throw new Error('Failed to create organization');
      }
      org = newOrg;
    }

    tracer.add('orgId', org.id);

    return { id: org.id, isNew: !existingOrgId };
  }

  async createOrUpdatePerson({
    searchQuery,
    tracer,
    orgId,
    affinityId,
  }: {
    searchQuery: {
      name: string;
      email?: string | null;
      /** The author's own first/last split, when the write named those fields.
       *  Carried alongside `name` because MATCHING still searches on the full
       *  name; only the create needs the halves. */
      firstName?: string | null;
      lastName?: string | null;
    };
    tracer: OperationsTracer;
    orgId?: number;
    /**
     * Pinned person id — supplied when the caller has already resolved
     * identity (an update by a bound external id). When set, we use this
     * person directly and NEVER re-search by name: a name search could match a
     * different person or spawn a duplicate, silently corrupting the binding.
     * The id's existence is confirmed via `getPersonById`, so a deleted record
     * surfaces as a 404 the caller maps to the not-found signal.
     */
    affinityId?: number;
  }): Promise<{
    id: number;
    isNew: boolean;
    orgAssociation: ParentAssociation;
    /** The live person, as the API last reported it. Handed back so the caller
     *  builds its result from the record this call already read, rather than
     *  fetching the same person again a moment later. */
    person: AffinityPersonRecord;
  } | null> {
    // A name is required only when we have to SEARCH for the person — a pinned
    // update writes by id and may carry no name (e.g. updating one field).
    if (affinityId == null && !searchQuery.name.trim()) {
      logger.warn('Skipping createOrUpdatePerson: no name provided', {
        email: searchQuery.email,
      });
      return null;
    }

    const existingPerson =
      affinityId != null ? { id: affinityId } : await this.findMatchingPerson(searchQuery);
    tracer.add('foundExistingPerson', !!existingPerson);

    let person: AffinityPersonRecord;
    // What became of the employer association this call was asked to make.
    // The caller reports it to the engine, which is what lets a matched person
    // whose own fields never changed say "attached" and mean it.
    let orgAssociation: ParentAssociation = orgId ? 'already' : 'none';
    if (existingPerson) {
      tracer.add('personAction', 'useExisting');

      // ONE read of the live person answers every question this branch asks of
      // it: does the pinned id still exist (a deleted record 404s here, which
      // the caller maps to the not-found signal), is the org already among the
      // employers, does the person already own the incoming address — and it is
      // the record the caller hands back. It used to be three GETs of the same
      // record moments apart, plus a fourth for the result payload; the person
      // cannot change between them, and each write below answers with the
      // updated record anyway.
      person = await this.client.getPersonById(existingPerson.id);

      // Each write below folds what it SENT back onto the record in hand — we
      // know what we wrote, so the snapshot stays current without depending on
      // what the PUT chooses to echo.
      if (orgId) {
        const joined = await attachPersonToOrganisation(this.client, { person, orgId });
        person = joined.person;
        orgAssociation = joined.association;
      }

      // Compare normalized, or a differently-cased spelling of an address the
      // person already owns gets appended as though it were a second address —
      // observed against fake-channels, and on the real API this same PUT is a
      // 422 when the address belongs to someone else.
      const authoredEmail = searchQuery.email?.trim();
      const incomingEmail = normalizeEmail(authoredEmail);
      if (authoredEmail && incomingEmail && !ownsEmail(person.emails, incomingEmail)) {
        // Trimmed, but with the authored capitalisation intact.
        const emails = [...(person.emails ?? []), authoredEmail];
        await this.client.updatePerson(person.id, { emails });
        person = { ...person, emails };
      }
    } else {
      tracer.add('personAction', 'create');
      const newPerson = await this.createPerson({
        name: searchQuery.name,
        firstName: searchQuery.firstName,
        lastName: searchQuery.lastName,
        email: searchQuery.email,
        orgId,
      });
      // Only a nameless write reaches here.
      if (!newPerson) return null;
      person = newPerson;
      // A person created WITH an org joins it in the same call.
      if (orgId) orgAssociation = 'made';
    }

    tracer.add('personId', person.id);

    return { id: person.id, isNew: !existingPerson, orgAssociation, person };
  }


  async createListEntry({
    listId,
    entityId,
    entityType,
    tracer,
  }: {
    listId: number;
    entityId: number;
    entityType: 'organization' | 'person';
    tracer: OperationsTracer;
  }): Promise<{ id: number; isNew: boolean } | null> {
    const list = await this.client.getListById(listId);
    tracer.add('listName', list.name);

    const existingEntryId = await this.client.getExistingListEntryId({
      list,
      entityId,
      entityType,
    });

    if (existingEntryId) {
      tracer.add('listEntryAction', 'useExisting');
      tracer.add('listEntryId', existingEntryId);
      return { id: existingEntryId, isNew: false };
    }

    tracer.add('listEntryAction', 'create');
    const listEntryId = await this.client.createListEntry({
      list,
      org: { id: entityId },
    });
    tracer.add('listEntryId', listEntryId);

    return listEntryId ? { id: listEntryId, isNew: true } : null;
  }

  async createNote({
    organizationId,
    personId,
    opportunityId,
    parentNoteId,
    content,
    type,
    tracer,
  }: {
    organizationId?: number;
    personId?: number;
    opportunityId?: number;
    /** Create the note as a REPLY to an existing note (POST /notes
     *  `parent_id`) — entity associations are the parent's, per the API. */
    parentNoteId?: number;
    content: string;
    type?: number;
    tracer: OperationsTracer;
  }): Promise<{ id: number } | null> {
    if (!content.trim()) {
      tracer.add('noteAction', 'skipped_empty');
      return null;
    }

    if (organizationId == null && personId == null && opportunityId == null && parentNoteId == null) {
      logger.warn('AffinityOperations.createNote: no parent entity or parent note — skipping');
      tracer.add('noteAction', 'skipped_no_parent');
      return null;
    }

    const note = await this.client.createNote({
      ...(organizationId != null ? { organization_ids: [organizationId] } : {}),
      ...(personId != null ? { person_ids: [personId] } : {}),
      ...(opportunityId != null ? { opportunity_ids: [opportunityId] } : {}),
      ...(parentNoteId != null ? { parent_id: parentNoteId } : {}),
      content,
      type,
    });
    tracer.add('noteAction', note ? 'created' : 'failed');
    return note ? { id: note.id } : null;
  }
}
