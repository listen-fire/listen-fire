// A tiny module for the module test kit's wire tests: a vendor that delivers notes signed with the install's secret, and a reply to a note that
// lands only in the module's state (the vendor is sent nothing). The kit fixture's inbox (test-modules/kit-fixture/inbox) has the same door
// and sends the vendor its reply; this one is a component, since only a component keeps state.
//   - a note whose id starts with `nostate-` is replied to without keeping anything, which a module that says it wrote and did not is.

import type { Adapter, AdapterManifest, EdgesFromResult, GetFieldValueInput, GetRelatedInput, InboundCheck, InboundCheckInput, RelatedResult, WriteInput, WriteResult } from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';
import type { Arrival } from 'engine-contracts';

import { ADAPTER_META_TYPE_ID, META_RECORD_TYPE } from 'movement-engine/public/catalog';
import { singleParentLink } from 'engine-contracts/adapter';
import { BaseAdapter } from '../../../../../packages/module-kit/adapter/base';
import { uniformWalk } from '../../../../../packages/module-kit/adapter/hop';
import { naturalName } from '../../../../../packages/module-kit/adapter/name_resolution';
import { defineModule, type ModuleContext } from '../../../../../packages/module-kit/define';
import { accepted, hmacSha256Hex, inboundRequest, refused, sameText } from '../../../../../packages/module-kit/inbound';

const ADAPTER_TYPE = 'kit_delivery';
const ACCOUNT_TYPE_ID = 'kit_delivery:account';
const NOTE_TYPE_ID = 'kit_delivery:note';
const REPLY_TYPE_ID = 'kit_delivery:reply';
const NOTES = 'Notes';
const REPLIES = 'Replies';

const ROOT: SchemaTypeDescriptor = {
  typeId: META_RECORD_TYPE,
  displayName: 'Kit delivery',
  description: 'Nothing here can be listed: a listen on `Notes` delivers each note.',
  fields: [],
  references: [{ fieldId: NOTES, targetTypeId: NOTE_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: NOTES, listenable: true, readable: false, description: 'Each note the vendor delivers.' }],
};

const NOTE: SchemaTypeDescriptor = {
  typeId: NOTE_TYPE_ID,
  displayName: 'Note',
  description: 'A note the vendor delivered. Reply along its `Replies` edge.',
  fields: [
    { fieldId: 'id', displayName: 'Id', kind: 'string', writable: false, required: true },
    { fieldId: 'text', displayName: 'Text', kind: 'string', writable: false, required: true },
  ],
  references: [{ fieldId: 'replies', targetTypeId: REPLY_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: REPLIES, writable: true, readable: false, description: 'Send a reply to this note (write only).' }],
};

const REPLY: SchemaTypeDescriptor = {
  typeId: REPLY_TYPE_ID,
  displayName: 'Reply',
  description: 'A reply to a note, written along its `Replies` edge.',
  fields: [{ fieldId: 'text', displayName: 'Text', kind: 'string', writable: true, required: true }],
  references: [],
};

const ENTRY_POINTS: SchemaEntryPoint[] = [
  { typeId: NOTE_TYPE_ID, displayName: 'Note', collectionName: NOTES, writable: false, readable: false, listenable: true, delivery: 'connection', identity: 'Id' },
  { typeId: REPLY_TYPE_ID, displayName: 'Reply', writable: false, readable: false },
];

const MANIFEST: AdapterManifest = {
  adapterType: ADAPTER_TYPE,
  displayName: 'Kit delivery',
  description: 'A made up vendor for the module test kit: notes delivered to the module, and a reply to one that lands in its state.',
  authoringHints: 'Listen on Notes; reply with write n-[:Replies]-> { Text }.',
  supportedTriggers: ['webhook'],
  methods: ['listEntryPoints', 'describe', 'edgesFrom', 'getFieldValue', 'getRelated', 'preprocessInbound', 'createRecord'],
  triggerKinds: ['KIT_DELIVERY'],
};

function noteArrivals(body: unknown): Arrival[] {
  const notes = typeof body === 'object' && body !== null ? Reflect.get(body, 'notes') : undefined;
  if (!Array.isArray(notes)) return [];
  return notes.flatMap((note: unknown): Arrival[] => {
    const id: unknown = typeof note === 'object' && note !== null ? Reflect.get(note, 'id') : undefined;
    const text: unknown = typeof note === 'object' && note !== null ? Reflect.get(note, 'text') : undefined;
    if (typeof id !== 'string' || typeof text !== 'string') return [];
    return [{ edge: NOTES, identity: id, landing: { recordId: id, recordType: 'Note', fields: { id, text, Id: id, Text: text } } }];
  });
}

function checkInbound(input: InboundCheckInput): InboundCheck {
  const request = inboundRequest(input);
  if (request.method !== 'POST') return refused(405);
  if (!request.replayed) {
    if (request.secret === undefined) return refused(401);
    const presented = (request.header('x-kit-signature') ?? '').replace(/^sha256=/, '');
    if (presented === '' || !sameText(hmacSha256Hex(request.secret, request.bytes), presented.toLowerCase())) return refused(401);
  }
  return accepted([], { arrivals: noteArrivals(request.json()) });
}

class KitDeliveryAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = ADAPTER_TYPE;
  readonly supportedTriggers = MANIFEST.supportedTriggers;

  constructor(private readonly ctx: ModuleContext) {
    super();
  }

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return ENTRY_POINTS;
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    if (typeRef === ADAPTER_META_TYPE_ID || typeRef === ACCOUNT_TYPE_ID) return { ...ROOT, typeId: ACCOUNT_TYPE_ID };
    switch (await this.resolveTypeRef(typeRef)) {
      case NOTE_TYPE_ID:
        return NOTE;
      case REPLY_TYPE_ID:
        return REPLY;
      default:
        return null;
    }
  }

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    return uniformWalk({ adapterType: ADAPTER_TYPE, at: position, root: ROOT, describe: (typeId) => this.describe(typeId) });
  }

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    return super.getFieldValue(input);
  }

  async getRelated(_input: GetRelatedInput): Promise<RelatedResult[]> {
    return [];
  }

  async checkInbound(input: InboundCheckInput): Promise<InboundCheck> {
    return checkInbound(input);
  }

  async createRecord(input: WriteInput): Promise<WriteResult> {
    const parent = singleParentLink(input);
    if (parent === undefined || naturalName(parent.edgeName) !== REPLIES) throw new Error('a reply is written along a note\'s edge: `write n-[:Replies]-> { Text: "…" }`.');
    const text = input.fields['Text'] ?? input.fields['text'];
    if (typeof text !== 'string' || text.trim() === '') throw new Error('`Text` is required and must be non-empty text.');
    if (!parent.externalId.startsWith('nostate-')) await this.ctx.kv.set(`replied/${parent.externalId}`, text.trim());
    const id = `reply-to-${parent.externalId}`;
    return { adapterType: ADAPTER_TYPE, externalId: id, recordType: 'Reply', data: { id, text: text.trim() } };
  }

  async updateRecord(): Promise<never> {
    throw new Error('a reply cannot be changed.');
  }

  async deleteRecord(): Promise<never> {
    throw new Error('a reply cannot be removed.');
  }
}

export const kitDeliveryModule = defineModule({
  kind: 'adapter',
  name: '@lf/kit-delivery',
  manifest: MANIFEST,
  credentials: [{ name: 'kit_delivery', kind: 'static', fields: [{ name: 'token', label: 'Token (any text the fake accepts)' }] }],
  protocolMinor: 6,
  inbound: { providerKey: 'kit_delivery', scheme: 'module' },
  create: (ctx) => new KitDeliveryAdapter(ctx),
});
