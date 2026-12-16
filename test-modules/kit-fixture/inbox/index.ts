// `@lf/kit-inbox`: a tiny module over a made up vendor whose only write answers
// a delivered record, which the module test kit's own tests run against. The
// vendor delivers notes to the module's door, signed `x-kit-signature:
// sha256=<hex>` with the install's secret; nothing can list them. A reply is
// written along a delivered note's `Replies` edge. `ctx.config.baseUrlOverride`
// (the kit's fake) replaces the vendor's address.

import type { Adapter, EdgesFromResult, GetFieldValueInput, GetRelatedInput, InboundCheck, InboundCheckInput, RelatedResult, WriteInput, WriteResult } from 'movement-engine/public/adapter';
import type { AdapterManifest } from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';
import type { Arrival } from 'engine-contracts';

import { ADAPTER_META_TYPE_ID, META_RECORD_TYPE } from 'movement-engine/public/catalog';
import { singleParentLink } from 'engine-contracts/adapter';
import { CredentialRefusedError, WriteNotAppliedError, defineModule, retryingFetch, type ModuleContext } from 'module-kit';
import { BaseAdapter } from 'module-kit/adapter/base';
import { uniformWalk } from 'module-kit/adapter/hop';
import { naturalName } from 'module-kit/adapter/name_resolution';
import { accepted, hmacSha256Hex, inboundRequest, refused, sameText } from 'module-kit/inbound';

const ADAPTER_TYPE = 'kit_inbox';
const ACCOUNT_TYPE_ID = 'kit_inbox:account';
const NOTE_TYPE_ID = 'kit_inbox:note';
const REPLY_TYPE_ID = 'kit_inbox:reply';
const NOTES = 'Notes';
const REPLIES = 'Replies';
const DEFAULT_BASE_URL = 'https://api.kit-inbox.invalid/v1';

const ROOT: SchemaTypeDescriptor = {
  typeId: META_RECORD_TYPE,
  displayName: 'Kit inbox',
  description: 'The inbox vendor. Nothing here can be listed: a listen on `Notes` delivers each note.',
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

export const KIT_INBOX_MANIFEST: AdapterManifest = {
  adapterType: ADAPTER_TYPE,
  displayName: 'Kit inbox',
  description: 'A made up vendor for the module test kit: notes delivered to the module, and a reply to one.',
  authoringHints: 'Listen on Notes; reply with write n-[:Replies]-> { Text }.',
  supportedTriggers: ['webhook'],
  methods: ['listEntryPoints', 'describe', 'edgesFrom', 'getFieldValue', 'getRelated', 'preprocessInbound', 'createRecord'],
  triggerKinds: ['KIT_INBOX'],
};

/** A note as the vendor delivers it: `{ "notes": [{ "id": "n1", "text": "hello" }] }`, one arrival on `Notes` each. */
export function noteArrivals(body: unknown): Arrival[] {
  const notes = typeof body === 'object' && body !== null ? Reflect.get(body, 'notes') : undefined;
  if (!Array.isArray(notes)) return [];
  return notes.flatMap((note: unknown): Arrival[] => {
    const id: unknown = typeof note === 'object' && note !== null ? Reflect.get(note, 'id') : undefined;
    const text: unknown = typeof note === 'object' && note !== null ? Reflect.get(note, 'text') : undefined;
    if (typeof id !== 'string' || typeof text !== 'string') return [];
    return [{ edge: NOTES, identity: id, landing: { recordId: id, recordType: 'Note', fields: { id, text, Id: id, Text: text } } }];
  });
}

/** A delivery the install's secret signed, its notes; anything else refused 401. */
export function checkKitInbound(input: InboundCheckInput): InboundCheck {
  const request = inboundRequest(input);
  if (request.method !== 'POST') return refused(405);
  if (!request.replayed) {
    if (request.secret === undefined) return refused(401);
    const presented = (request.header('x-kit-signature') ?? '').replace(/^sha256=/, '');
    if (presented === '' || !sameText(hmacSha256Hex(request.secret, request.bytes), presented.toLowerCase())) return refused(401);
  }
  return accepted([], { arrivals: noteArrivals(request.json()) });
}

class InboxClient {
  private readonly fetchImpl: typeof fetch;

  constructor(
    private readonly token: string,
    private readonly base: string,
    fetchImpl: typeof fetch,
  ) {
    this.fetchImpl = retryingFetch(fetchImpl);
  }

  async reply(noteId: string, text: string): Promise<string> {
    const path = `/notes/${encodeURIComponent(noteId)}/replies`;
    const res = await this.fetchImpl(`${this.base.replace(/\/+$/, '')}${path}`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${this.token}`, Accept: 'application/json', 'Content-Type': 'application/json' },
      body: JSON.stringify({ text }),
    });
    const body = await res.text();
    if (res.status === 401) throw new CredentialRefusedError('Kit inbox refused the token (401): check the credential.');
    if (!res.ok) throw new WriteNotAppliedError(`Kit inbox answered POST ${path} with ${res.status}: ${body.slice(0, 200)}`);
    const answered: unknown = JSON.parse(body);
    const id: unknown = typeof answered === 'object' && answered !== null ? Reflect.get(answered, 'id') : undefined;
    if (typeof id !== 'string') throw new Error(`Kit inbox answered POST ${path} without an id`);
    return id;
  }
}

type ClientSource = () => Promise<InboxClient>;

export class KitInboxAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = ADAPTER_TYPE;
  readonly supportedTriggers = KIT_INBOX_MANIFEST.supportedTriggers;

  constructor(private readonly client: ClientSource) {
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
    return checkKitInbound(input);
  }

  async createRecord(input: WriteInput): Promise<WriteResult> {
    const parent = singleParentLink(input);
    if (parent === undefined || naturalName(parent.edgeName) !== REPLIES) throw new Error('KitInboxAdapter.createRecord: a reply is written along a note\'s edge: `write n-[:Replies]-> { Text: "…" }`.');
    const text = input.fields['Text'] ?? input.fields['text'];
    if (typeof text !== 'string' || text.trim() === '') throw new Error('KitInboxAdapter.createRecord: `Text` is required and must be non-empty text.');
    const id = await (await this.client()).reply(parent.externalId, text.trim());
    return { adapterType: ADAPTER_TYPE, externalId: id, recordType: 'Reply', data: { id, text: text.trim() } };
  }

  async updateRecord(): Promise<never> {
    throw new Error('KitInboxAdapter.updateRecord: a reply cannot be changed.');
  }

  async deleteRecord(): Promise<never> {
    throw new Error('KitInboxAdapter.deleteRecord: a reply cannot be removed.');
  }
}

function clientFrom(ctx: ModuleContext): ClientSource {
  return async () => {
    const token = (await ctx.credential.fields())['token'];
    if (token === undefined || token === '') throw new Error('Kit inbox: the connected credential holds no token.');
    return new InboxClient(token, ctx.config.baseUrlOverride ?? DEFAULT_BASE_URL, ctx.fetch);
  };
}

export const kitInboxModule = defineModule({
  kind: 'adapter',
  name: '@lf/kit-inbox',
  manifest: KIT_INBOX_MANIFEST,
  credentials: [{ name: 'kit_inbox', kind: 'static', fields: [{ name: 'token', label: 'Token (any text the fake accepts)' }] }],
  protocolMinor: 6,
  inbound: { providerKey: 'kit_inbox', scheme: 'module' },
  create: (ctx) => new KitInboxAdapter(clientFrom(ctx)),
});

export default kitInboxModule;
