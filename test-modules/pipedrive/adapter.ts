// Pipedrive adapter: deals, persons and organizations as a graph, the links a
// deal and a person carry as edges, and a person created.
//
// The type graph is `schema.ts`; the API and the normalisation of Pipedrive's
// objects are `api_client.ts`. Nothing is updated or deleted.

import type { Adapter, EdgesFromResult, GetFieldValueInput, GetRelatedInput, RelatedResult, WriteInput, WriteResult } from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';

import { ADAPTER_META_TYPE_ID, META_RECORD_TYPE, makeStablePosition, positionData } from 'movement-engine/public/catalog';
import { BaseAdapter } from 'module-kit/adapter/base';
import { uniformWalk } from 'module-kit/adapter/hop';
import { naturalName } from 'module-kit/adapter/name_resolution';

import {
  PipedriveApiError,
  isObject,
  normalizeDeal,
  normalizeOrganization,
  normalizePerson,
  type PipedriveClient,
  type PipedriveNewPerson,
  type PipedriveObject,
} from './api_client';
import { PIPEDRIVE_MANIFEST } from './manifest';
import { PIPEDRIVE_ACCOUNT_DESCRIPTOR, PIPEDRIVE_ROOT, describePipedriveType, pipedriveEntryPoints } from './schema';
import {
  PIPEDRIVE_ACCOUNT_TYPE_ID,
  PIPEDRIVE_ADAPTER_TYPE,
  PIPEDRIVE_DEALS_COLLECTION,
  PIPEDRIVE_DEAL_DISPLAY_NAME,
  PIPEDRIVE_ORGANIZATIONS_COLLECTION,
  PIPEDRIVE_ORGANIZATION_DISPLAY_NAME,
  PIPEDRIVE_ORGANIZATION_EDGE,
  PIPEDRIVE_PERSONS_COLLECTION,
  PIPEDRIVE_PERSON_DISPLAY_NAME,
  PIPEDRIVE_PERSON_EDGE,
  PIPEDRIVE_PERSON_TYPE_ID,
} from './types';

/** Where the adapter gets a credentialed client. */
export type PipedriveClientSource = () => Promise<PipedriveClient>;

export class PipedriveAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = PIPEDRIVE_ADAPTER_TYPE;
  readonly supportedTriggers = PIPEDRIVE_MANIFEST.supportedTriggers;

  /** `client` hands back a credentialed client per call and throws, naming
   *  why, when the credential holds no token. */
  constructor(private readonly client: PipedriveClientSource) {
    super();
  }

  // ── 1. Schema introspection ────────────────────────────────────────────

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return pipedriveEntryPoints();
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    if (typeRef === ADAPTER_META_TYPE_ID || typeRef === PIPEDRIVE_ACCOUNT_TYPE_ID) return PIPEDRIVE_ACCOUNT_DESCRIPTOR;
    return describePipedriveType(await this.resolveTypeRef(typeRef));
  }

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    return uniformWalk({
      adapterType: PIPEDRIVE_ADAPTER_TYPE,
      at: position,
      root: PIPEDRIVE_ROOT,
      describe: (typeId) => this.describe(typeId),
    });
  }

  // ── 2. Field-level access ──────────────────────────────────────────────
  // Every position carries its record inline, keyed by field id, so the
  // base class's lookup reads it.

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    if (input.position.adapterType !== PIPEDRIVE_ADAPTER_TYPE) {
      throw new Error(`PipedriveAdapter.getFieldValue received a position from a different adapter ('${input.position.adapterType}').`);
    }
    return super.getFieldValue(input);
  }

  // ── 3. Traversal ───────────────────────────────────────────────────────

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.position.adapterType !== PIPEDRIVE_ADAPTER_TYPE) {
      throw new Error(`PipedriveAdapter.getRelated received a position from a different adapter ('${input.position.adapterType}').`);
    }
    if (input.direction !== 'outgoing') return [];

    // The root's collection names cross verbatim (a meta position carries no
    // type to resolve an edge against), so match them before the resolver.
    if (input.position.recordType === META_RECORD_TYPE) return this.rootCollection(input);

    const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
    const held = positionData(input.position);
    const data: PipedriveObject = isObject(held) ? held : {};
    const linked = (key: string) => (typeof data[key] === 'string' && data[key] !== '' ? data[key] : undefined);
    switch (edgeId) {
      case PIPEDRIVE_PERSON_EDGE: {
        const person = linked('person_id');
        return person === undefined ? [] : this.fetched(async (client) => personPosition(await client.getPerson(person)));
      }
      case PIPEDRIVE_ORGANIZATION_EDGE: {
        const organization = linked('org_id');
        return organization === undefined ? [] : this.fetched(async (client) => organizationPosition(await client.getOrganization(organization)));
      }
      default:
        return [];
    }
  }

  /** The root's collections. Pipedrive is asked for no filter, so the WHERE is
   *  the engine's over what comes back; a LIMIT is taken only when nothing
   *  narrows or reorders the rows first (`GetRelatedInput.limit`'s contract). */
  private async rootCollection(input: GetRelatedInput): Promise<RelatedResult[]> {
    const limit = input.where === undefined && input.orderBy === undefined ? input.limit : undefined;
    const client = await this.client();
    switch (input.fieldId) {
      case PIPEDRIVE_DEALS_COLLECTION:
        return (await client.listDeals(limit)).map(dealPosition);
      case PIPEDRIVE_PERSONS_COLLECTION:
        return (await client.listPersons(limit)).map(personPosition);
      case PIPEDRIVE_ORGANIZATIONS_COLLECTION:
        return (await client.listOrganizations(limit)).map(organizationPosition);
      default:
        return [];
    }
  }

  /** One record fetched by id: none when Pipedrive has no such record. */
  private async fetched(read: (client: PipedriveClient) => Promise<RelatedResult>): Promise<RelatedResult[]> {
    try {
      return [await read(await this.client())];
    } catch (error) {
      if (error instanceof PipedriveApiError && error.status === 404) return [];
      throw error;
    }
  }

  // ── 4. Writes ──────────────────────────────────────────────────────────

  async createRecord(input: WriteInput): Promise<WriteResult> {
    if ((await this.resolveTypeRef(input.recordType)) !== PIPEDRIVE_PERSON_TYPE_ID) {
      throw new Error(`PipedriveAdapter.createRecord: "${input.recordType}" cannot be created; this module creates a Person only.`);
    }
    const resolver = await this.resolver({ types: [input.recordType] });
    const type = naturalName(input.recordType);
    const fields: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(input.fields)) {
      fields[resolver.tryFieldId(type, naturalName(key)) ?? key] = value;
    }
    const created = await (await this.client()).createPerson(newPerson(fields));
    const data = normalizePerson(created);
    return { adapterType: PIPEDRIVE_ADAPTER_TYPE, externalId: data.id, recordType: PIPEDRIVE_PERSON_DISPLAY_NAME, data: { ...data } };
  }

  async updateRecord(): Promise<never> {
    throw new Error('PipedriveAdapter.updateRecord: changing a Pipedrive record is not supported; this module creates a Person only.');
  }

  async deleteRecord(): Promise<never> {
    throw new Error('PipedriveAdapter.deleteRecord: removing a Pipedrive record is not supported; this module creates a Person only.');
  }
}

/** A `Person` write's fields (by field id) as Pipedrive's create body. */
function newPerson(fields: Record<string, unknown>): PipedriveNewPerson {
  const name = fields['name'];
  if (typeof name !== 'string' || name.trim() === '') {
    throw new Error('PipedriveAdapter.createRecord: `Name` is required and must be non-empty text.');
  }
  const person: PipedriveNewPerson = { name: name.trim() };
  const email = fields['email'];
  if (typeof email === 'string' && email.trim() !== '') person.emails = [{ value: email.trim(), primary: true }];
  const phone = fields['phone'];
  if (typeof phone === 'string' && phone.trim() !== '') person.phones = [{ value: phone.trim(), primary: true }];
  return person;
}

// ── Position minting ────────────────────────────────────────────────────────
// Every record has a durable Pipedrive id, so every position is stable.

function dealPosition(o: PipedriveObject): RelatedResult {
  const data = normalizeDeal(o);
  return { position: makeStablePosition({ adapterType: PIPEDRIVE_ADAPTER_TYPE, recordType: PIPEDRIVE_DEAL_DISPLAY_NAME, recordId: data.id, data }) };
}

function personPosition(o: PipedriveObject): RelatedResult {
  const data = normalizePerson(o);
  return { position: makeStablePosition({ adapterType: PIPEDRIVE_ADAPTER_TYPE, recordType: PIPEDRIVE_PERSON_DISPLAY_NAME, recordId: data.id, data }) };
}

function organizationPosition(o: PipedriveObject): RelatedResult {
  const data = normalizeOrganization(o);
  return { position: makeStablePosition({ adapterType: PIPEDRIVE_ADAPTER_TYPE, recordType: PIPEDRIVE_ORGANIZATION_DISPLAY_NAME, recordId: data.id, data }) };
}
