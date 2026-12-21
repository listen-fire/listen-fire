// `@lf/kit-rpc`: a tiny module over a made up vendor that is reached as an MCP server is, which the module test
// kit's own tests run against. Every request is one JSON-RPC POST to the one address the credential's `url` holds
// (`lf.addressField`), so nothing in a request's method or path tells a read from a write: only its body does.
// Each call starts with an `initialize`, as an MCP client's session does. A thing's `Labels` are read by their codes, which the hop's WHERE
// names (`-[l:Labels WHERE l.Code == "red"]->`), as Google Sheets' cells are read by their addresses: with no code there is nothing to read.

import type { Adapter, EdgesFromResult, GetFieldValueInput, GetRelatedInput, RelatedResult, WriteInput, WriteResult } from 'movement-engine/public/adapter';
import type { AdapterManifest } from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';
import type { Expression } from 'engine-contracts/expression/expression';

import { ADAPTER_META_TYPE_ID, META_RECORD_TYPE, makeStablePosition, positionData } from 'movement-engine/public/catalog';
import { CredentialRefusedError, WriteNotAppliedError, defineModule, retryingFetch, type ModuleContext } from 'module-kit';
import { BaseAdapter } from 'module-kit/adapter/base';
import { uniformWalk } from 'module-kit/adapter/hop';

const ADAPTER_TYPE = 'kit_rpc';
const ACCOUNT_TYPE_ID = 'kit_rpc:account';
const THING_TYPE_ID = 'kit_rpc:thing';
const LABEL_TYPE_ID = 'kit_rpc:label';
const THINGS = 'Things';
const LABELS = 'Labels';

const ROOT: SchemaTypeDescriptor = {
  typeId: META_RECORD_TYPE,
  displayName: 'Kit RPC',
  description: 'The RPC vendor. Walk `Things`.',
  fields: [],
  references: [{ fieldId: THINGS, targetTypeId: THING_TYPE_ID, cardinality: 'many', direction: 'outgoing', name: THINGS, description: 'Every thing.' }],
};

const THING: SchemaTypeDescriptor = {
  typeId: THING_TYPE_ID,
  displayName: 'Thing',
  description: 'A thing. Make one with `write rpc-[:Things]-> { Name: "Anvil" }`.',
  fields: [
    { fieldId: 'id', displayName: 'Id', kind: 'string', writable: false, required: true },
    { fieldId: 'name', displayName: 'Name', kind: 'string', writable: true, required: true },
  ],
  references: [
    {
      fieldId: LABELS,
      targetTypeId: LABEL_TYPE_ID,
      cardinality: 'many',
      direction: 'outgoing',
      name: LABELS,
      description: 'The thing\'s labels, read by their codes: `-[l:Labels WHERE l.Code == "red"]->`. With no code in the WHERE there is nothing to read.',
      capability: { filter: 'native', supportsLimit: false },
    },
  ],
};

const LABEL: SchemaTypeDescriptor = {
  typeId: LABEL_TYPE_ID,
  displayName: 'Label',
  description: 'A label on a thing, read by its code.',
  fields: [
    { fieldId: 'Code', displayName: 'Code', kind: 'string', writable: false, required: true },
    { fieldId: 'Text', displayName: 'Text', kind: 'string', writable: false, required: true },
  ],
  references: [],
};

// A label is listed though it cannot be read on its own, as Google Sheets lists its Cell, so a program can name it and its fields are checked.
const ENTRY_POINTS: SchemaEntryPoint[] = [
  { typeId: THING_TYPE_ID, displayName: 'Thing', writable: true, readable: true, collectionName: THINGS, description: 'Every thing.' },
  { typeId: LABEL_TYPE_ID, displayName: 'Label', writable: false, readable: false },
];

export const KIT_RPC_MANIFEST: AdapterManifest = {
  adapterType: ADAPTER_TYPE,
  displayName: 'Kit RPC',
  description: 'A made up vendor for the module test kit, reached by JSON-RPC calls to one address: things, and a thing made.',
  authoringHints: 'Read rpc-[:Things]->; make a thing with write rpc-[:Things]-> { Name }.',
  supportedTriggers: [],
  methods: ['listEntryPoints', 'describe', 'edgesFrom', 'getFieldValue', 'getRelated', 'createRecord'],
};

type Thing = { id: string; name: string };
type Label = { Code: string; Text: string };

/** The codes a hop's WHERE asks for: each `Code == "<code>"`, under AND or OR. */
function codesIn(where: Expression | undefined): string[] {
  const found: string[] = [];
  const visit = (e: Expression): void => {
    if (e.type === 'logical' && (e.op === 'and' || e.op === 'or')) return e.operands.forEach(visit);
    if (e.type !== 'compare' || e.op !== 'eq') return;
    // `l.Code` inside the hop arrives as a field of the hop (edge_property).
    const property = [e.left, e.right].find((side) => side.type === 'property' || side.type === 'edge_property');
    const literal = [e.left, e.right].find((side) => side.type === 'static');
    if ((property?.type !== 'property' && property?.type !== 'edge_property') || property.propertyTypeId.toLowerCase() !== 'code') return;
    if (literal?.type === 'static' && typeof literal.value === 'string' && !found.includes(literal.value)) found.push(literal.value);
  };
  if (where !== undefined) visit(where);
  return found;
}

function field(value: unknown, key: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, key) : undefined;
}

function thingOf(value: unknown): Thing | undefined {
  const id = field(value, 'id');
  const name = field(value, 'name');
  return typeof id === 'string' && typeof name === 'string' ? { id, name } : undefined;
}

// One count for the module's every request, as an MCP client numbers each request of its session: the same read sent twice carries two numbers.
let requestsSent = 0;

class RpcClient {
  // A read changes nothing, so it is sent again after any failure; a write only where nothing was applied, as module-kit decides for a POST.
  private readonly reads: typeof fetch;
  private readonly writes: typeof fetch;

  constructor(
    private readonly url: string,
    private readonly token: string,
    fetchImpl: typeof fetch,
  ) {
    this.reads = retryingFetch(fetchImpl, { mayRetry: () => true });
    this.writes = retryingFetch(fetchImpl);
  }

  private async call(method: string, params: unknown, write: boolean): Promise<unknown> {
    const sent = { jsonrpc: '2.0', id: ++requestsSent, method, ...(params === undefined ? {} : { params }) };
    const res = await (write ? this.writes : this.reads)(this.url, {
      method: 'POST',
      headers: { Authorization: `Bearer ${this.token}`, Accept: 'application/json', 'Content-Type': 'application/json' },
      body: JSON.stringify(sent),
    });
    const body = await res.text();
    if (res.status === 401) throw new CredentialRefusedError('Kit RPC refused the token (401): check the credential.');
    if (!res.ok) {
      const said = `Kit RPC answered ${method} with ${res.status}: ${body.slice(0, 200)}`;
      throw write ? new WriteNotAppliedError(said) : new Error(said);
    }
    const answered: unknown = JSON.parse(body);
    const error = field(answered, 'error');
    if (error !== undefined) throw new Error(`Kit RPC refused ${method}: ${String(field(error, 'message'))}`);
    return field(answered, 'result');
  }

  async listThings(): Promise<Thing[]> {
    await this.call('initialize', undefined, false);
    const things: Thing[] = [];
    let cursor: string | undefined;
    do {
      const page = await this.call('tools/call', { name: 'list_things', arguments: cursor === undefined ? {} : { cursor } }, false);
      const listed = field(page, 'things');
      things.push(...(Array.isArray(listed) ? listed.flatMap((thing) => thingOf(thing) ?? []) : []));
      const next = field(page, 'next');
      cursor = typeof next === 'string' ? next : undefined;
    } while (cursor !== undefined);
    return things;
  }

  async labels(thing: string, codes: string[]): Promise<Label[]> {
    await this.call('initialize', undefined, false);
    const answered = field(await this.call('tools/call', { name: 'get_labels', arguments: { thing, codes } }, false), 'labels');
    return Array.isArray(answered)
      ? answered.flatMap((label): Label[] => {
          const code = field(label, 'code');
          const text = field(label, 'text');
          return typeof code === 'string' && typeof text === 'string' ? [{ Code: code, Text: text }] : [];
        })
      : [];
  }

  async createThing(name: string): Promise<Thing> {
    await this.call('initialize', undefined, false);
    const made = thingOf(await this.call('tools/call', { name: 'create_thing', arguments: { name } }, true));
    if (made === undefined) throw new Error('Kit RPC answered create_thing without a thing');
    return made;
  }
}

type ClientSource = () => Promise<RpcClient>;

function thingPosition(thing: Thing): RelatedResult {
  return { position: makeStablePosition({ adapterType: ADAPTER_TYPE, recordType: 'Thing', recordId: thing.id, data: { ...thing } }) };
}

export class KitRpcAdapter extends BaseAdapter implements Adapter {
  readonly adapterType = ADAPTER_TYPE;
  readonly supportedTriggers = KIT_RPC_MANIFEST.supportedTriggers;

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
      case LABEL_TYPE_ID:
        return LABEL;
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

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.direction !== 'outgoing') return [];
    if (input.position.recordType === META_RECORD_TYPE && input.fieldId === THINGS) return (await (await this.client()).listThings()).map(thingPosition);
    if (input.position.recordType !== 'Thing' || (await this.resolveEdgeReadId(input.position.recordType, input.fieldId)) !== LABELS) return [];
    const codes = codesIn(input.where);
    if (codes.length === 0) return [];
    const thing = field(positionData(input.position), 'id');
    if (typeof thing !== 'string') return [];
    const labels = await (await this.client()).labels(thing, codes);
    return labels.map((label) => ({ position: makeStablePosition({ adapterType: ADAPTER_TYPE, recordType: 'Label', recordId: `${thing}:${label.Code}`, data: { ...label } }) }));
  }

  async createRecord(input: WriteInput): Promise<WriteResult> {
    if ((await this.resolveTypeRef(input.recordType)) !== THING_TYPE_ID) throw new Error(`KitRpcAdapter.createRecord: "${input.recordType}" cannot be created; this module makes a Thing only.`);
    const name = input.fields['Name'] ?? input.fields['name'];
    if (typeof name !== 'string' || name.trim() === '') throw new Error('KitRpcAdapter.createRecord: `Name` is required and must be non-empty text.');
    const made = await (await this.client()).createThing(name.trim());
    return { adapterType: ADAPTER_TYPE, externalId: made.id, recordType: 'Thing', data: { ...made } };
  }

  async updateRecord(): Promise<never> {
    throw new Error('KitRpcAdapter.updateRecord: a thing cannot be changed.');
  }

  async deleteRecord(): Promise<never> {
    throw new Error('KitRpcAdapter.deleteRecord: a thing cannot be removed.');
  }
}

/** The server's whole address is the credential's own, never the kit's `--base-url`: that is what the kit's `{baseUrl}` answer is for. */
function clientFrom(ctx: ModuleContext): ClientSource {
  return async () => {
    const fields = await ctx.credential.fields();
    const url = fields['url'];
    const token = fields['token'];
    if (url === undefined || url === '') throw new Error('Kit RPC: the connected credential holds no url.');
    if (token === undefined || token === '') throw new Error('Kit RPC: the connected credential holds no token.');
    return new RpcClient(url, token, ctx.fetch);
  };
}

export const kitRpcModule = defineModule({
  kind: 'adapter',
  name: '@lf/kit-rpc',
  manifest: KIT_RPC_MANIFEST,
  credentials: [
    {
      name: 'kit_rpc',
      kind: 'static',
      fields: [
        { name: 'url', label: 'The server’s address, path included' },
        { name: 'token', label: 'Token (any text the fake accepts)' },
      ],
    },
  ],
  create: (ctx) => new KitRpcAdapter(clientFrom(ctx)),
});

export default kitRpcModule;
