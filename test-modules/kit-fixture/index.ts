// `@lf/kit-fixture`: a tiny module over a made up vendor, which the module test
// kit's own tests run against. Things have an owner (a person), and a thing can
// be made. `ctx.config.baseUrlOverride` (the dev loop's fake) replaces the
// vendor's address; the setting `fault` switches on one deliberate mistake.

import type { Adapter, EdgesFromResult, GetFieldValueInput, GetRelatedInput, RelatedResult, WriteInput, WriteResult } from 'movement-engine/public/adapter';
import type { AdapterManifest } from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaFieldDescriptor, SchemaReferenceDescriptor, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';

import { ADAPTER_META_TYPE_ID, META_RECORD_TYPE, makeStablePosition, positionData } from 'movement-engine/public/catalog';
import { defineModule, type ModuleContext } from 'module-kit';
import { BaseAdapter } from 'module-kit/adapter/base';
import { uniformWalk } from 'module-kit/adapter/hop';
import { naturalName } from 'module-kit/adapter/name_resolution';

import { FixtureApiError, KitFixtureClient, faultOf, normalizePerson, normalizeThing } from './client';

const ADAPTER_TYPE = 'kit_fixture';
const ACCOUNT_TYPE_ID = 'kit_fixture:account';
const THING_TYPE_ID = 'kit_fixture:thing';
const PERSON_TYPE_ID = 'kit_fixture:person';
const THING_NAME = 'Thing';
const PERSON_NAME = 'Person';
const THINGS = 'Things';
const PEOPLE = 'People';
const OWNER_EDGE = 'owner_edge';

const field = (fieldId: string, displayName: string, kind: SchemaFieldDescriptor['kind'], extra: Partial<SchemaFieldDescriptor> = {}): SchemaFieldDescriptor => ({
  fieldId,
  displayName,
  kind,
  writable: false,
  required: false,
  ...extra,
});

const THINGS_DESCRIPTION = 'Every thing. A thing is made with `write fx-[:Things]-> { Name: "Anvil", Size: 3 }`.';
const PEOPLE_DESCRIPTION = 'Every person.';

const ROOT: SchemaTypeDescriptor = {
  typeId: META_RECORD_TYPE,
  displayName: 'Kit fixture',
  description: 'The fixture vendor. Walk `Things` or `People`.',
  fields: [],
  references: [
    { fieldId: THINGS, targetTypeId: THING_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: THINGS, description: THINGS_DESCRIPTION },
    { fieldId: PEOPLE, targetTypeId: PERSON_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: PEOPLE, description: PEOPLE_DESCRIPTION },
  ],
};

const OWNER: SchemaReferenceDescriptor = {
  fieldId: OWNER_EDGE,
  targetTypeId: PERSON_TYPE_ID,
  cardinality: 'one',
  direction: 'outgoing',
  name: 'Owner',
  description: 'The person who owns the thing; nothing for a thing nobody owns.',
};

const THING: SchemaTypeDescriptor = {
  typeId: THING_TYPE_ID,
  displayName: THING_NAME,
  description: 'A thing, with a size and an owner. Walk `Owner`.',
  fields: [
    field('id', 'Id', 'string', { required: true }),
    field('name', 'Name', 'string', { required: true, writable: true }),
    field('size', 'Size', 'number', { writable: true }),
    field('status', 'Status', 'enum', { enumValues: ['active', 'archived'] }),
    field('owner_id', 'Owner Id', 'string', { description: 'The owner’s id; walk `Owner` rather than handle it.' }),
  ],
  references: [OWNER],
};

const PERSON: SchemaTypeDescriptor = {
  typeId: PERSON_TYPE_ID,
  displayName: PERSON_NAME,
  description: 'A person who owns things.',
  fields: [field('id', 'Id', 'string', { required: true }), field('name', 'Name', 'string', { required: true })],
  references: [],
};

const ENTRY_POINTS: SchemaEntryPoint[] = [
  { typeId: THING_TYPE_ID, displayName: THING_NAME, writable: true, readable: true, collectionName: THINGS, description: THINGS_DESCRIPTION },
  { typeId: PERSON_TYPE_ID, displayName: PERSON_NAME, writable: false, readable: true, collectionName: PEOPLE, description: PEOPLE_DESCRIPTION },
];

export const KIT_FIXTURE_MANIFEST: AdapterManifest = {
  adapterType: ADAPTER_TYPE,
  displayName: 'Kit fixture',
  description: 'A made up vendor for the module test kit: things, their owners, and a thing made.',
  authoringHints: 'Follow a thing to its owner by edge: thing-[:Owner]->. Make a thing with write fx-[:Things]-> { Name, Size }.',
  supportedTriggers: [],
  methods: ['listEntryPoints', 'describe', 'edgesFrom', 'getFieldValue', 'getRelated', 'createRecord'],
  requiredCredentialType: 'KIT_FIXTURE',
  triggerKinds: ['KIT_FIXTURE'],
};

type ClientSource = () => Promise<KitFixtureClient>;

export class KitFixtureAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = ADAPTER_TYPE;
  readonly supportedTriggers = KIT_FIXTURE_MANIFEST.supportedTriggers;

  constructor(private readonly client: ClientSource) {
    super();
  }

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return ENTRY_POINTS;
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    if (typeRef === ADAPTER_META_TYPE_ID || typeRef === ACCOUNT_TYPE_ID) return { ...ROOT, typeId: ACCOUNT_TYPE_ID };
    switch (await this.resolveTypeRef(typeRef)) {
      case THING_TYPE_ID:
        return THING;
      case PERSON_TYPE_ID:
        return PERSON;
      default:
        return null;
    }
  }

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    return uniformWalk({ adapterType: ADAPTER_TYPE, at: position, root: ROOT, describe: (typeId) => this.describe(typeId) });
  }

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    if (input.position.adapterType !== ADAPTER_TYPE) throw new Error(`KitFixtureAdapter.getFieldValue received a position from a different adapter ('${input.position.adapterType}').`);
    return super.getFieldValue(input);
  }

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.position.adapterType !== ADAPTER_TYPE) throw new Error(`KitFixtureAdapter.getRelated received a position from a different adapter ('${input.position.adapterType}').`);
    if (input.direction !== 'outgoing') return [];
    if (input.position.recordType === META_RECORD_TYPE) return this.rootCollection(input);

    if ((await this.resolveEdgeReadId(input.position.recordType, input.fieldId)) !== OWNER_EDGE) return [];
    const held = positionData(input.position);
    const owner = typeof held === 'object' && held !== null ? Reflect.get(held, 'owner_id') : undefined;
    if (typeof owner !== 'string' || owner === '') return [];
    try {
      return [personPosition(await (await this.client()).getPerson(owner))];
    } catch (error) {
      if (error instanceof FixtureApiError && error.status === 404) return [];
      throw error;
    }
  }

  /** A LIMIT is taken only when nothing narrows or reorders the rows first (`GetRelatedInput.limit`'s contract). */
  private async rootCollection(input: GetRelatedInput): Promise<RelatedResult[]> {
    const limit = input.where === undefined && input.orderBy === undefined ? input.limit : undefined;
    const client = await this.client();
    switch (input.fieldId) {
      case THINGS:
        return (await client.listThings(limit)).map(thingPosition);
      case PEOPLE:
        return (await client.listPeople()).map(personPosition);
      default:
        return [];
    }
  }

  async createRecord(input: WriteInput): Promise<WriteResult> {
    if ((await this.resolveTypeRef(input.recordType)) !== THING_TYPE_ID) {
      throw new Error(`KitFixtureAdapter.createRecord: "${input.recordType}" cannot be created; this module makes a Thing only.`);
    }
    const resolver = await this.resolver({ types: [input.recordType] });
    const type = naturalName(input.recordType);
    const fields: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(input.fields)) fields[resolver.tryFieldId(type, naturalName(key)) ?? key] = value;
    const name = fields['name'];
    if (typeof name !== 'string' || name.trim() === '') throw new Error('KitFixtureAdapter.createRecord: `Name` is required and must be non-empty text.');
    const size = fields['size'];
    const created = normalizeThing(await (await this.client()).createThing({ name: name.trim(), ...(typeof size === 'number' ? { size } : {}) }));
    return { adapterType: ADAPTER_TYPE, externalId: created.id, recordType: THING_NAME, data: { ...created } };
  }

  async updateRecord(): Promise<never> {
    throw new Error('KitFixtureAdapter.updateRecord: changing a record is not supported; this module makes a Thing only.');
  }

  async deleteRecord(): Promise<never> {
    throw new Error('KitFixtureAdapter.deleteRecord: removing a record is not supported; this module makes a Thing only.');
  }
}

function thingPosition(o: Record<string, unknown>): RelatedResult {
  const data = normalizeThing(o);
  return { position: makeStablePosition({ adapterType: ADAPTER_TYPE, recordType: THING_NAME, recordId: data.id, data }) };
}

function personPosition(o: Record<string, unknown>): RelatedResult {
  const data = normalizePerson(o);
  return { position: makeStablePosition({ adapterType: ADAPTER_TYPE, recordType: PERSON_NAME, recordId: data.id, data }) };
}

/** The client the context's credential reaches the vendor with. */
export function kitFixtureClientFrom(ctx: ModuleContext): ClientSource {
  const fault = faultOf(ctx.config.constructionArgs['fault']);
  const repeatHeader = ctx.config.constructionArgs['repeat_header'] || undefined;
  return async () => {
    const fields = await ctx.credential.fields();
    const token = fields['token'];
    if (token === undefined || token === '') throw new Error('Kit fixture: the connected credential holds no token. Add one: listen-fire credential add --module @lf/kit-fixture <name>.');
    const baseUrl = ctx.config.baseUrlOverride;
    return new KitFixtureClient({ token, ...(baseUrl !== undefined ? { baseUrl } : {}), fetch: ctx.fetch, log: ctx.log, ...(fault !== undefined ? { fault } : {}), ...(repeatHeader !== undefined ? { repeatHeader } : {}) });
  };
}

export const kitFixtureModule = defineModule({
  kind: 'adapter',
  name: '@lf/kit-fixture',
  manifest: KIT_FIXTURE_MANIFEST,
  credentials: [{ name: 'kit_fixture', kind: 'static', fields: [{ name: 'token', label: 'Token (any text the fake accepts)' }] }],
  settings: [
    { name: 'fault', label: 'A deliberate mistake to switch on, for the module test kit to catch (resend-write, phantom-write, ignore-wait, first-page-only, unknown-field, double-sized-write)', optional: true },
    { name: 'repeat_header', label: 'A header to send with each create, holding a key that makes it safe to send again; the fake honours it when KIT_FIXTURE_FAKE_REPEAT_HEADER names it', optional: true },
  ],
  create: (ctx) => new KitFixtureAdapter(kitFixtureClientFrom(ctx)),
});

export default kitFixtureModule;
