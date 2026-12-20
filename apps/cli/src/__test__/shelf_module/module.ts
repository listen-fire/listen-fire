// A module whose description reads its state, as a module that lists what a person granted it does: each name kept
// under "shelves" is a collection of the connection, so the catalog shows it only when the state is lent. Creating a
// `Shelves` record tells the vendor and keeps its name there; reading a shelf asks the vendor for two pages, so
// `modules test` sees it page. Listing its collections also tries a write and says in its log what the host answered,
// so a test reads what describing was lent.

import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { CredentialRefusedError } from '../../../../../packages/module-kit/adapter_protocol';
import { defineModule, type ModuleContext } from '../../../../../packages/module-kit/define';
import { retryingFetch } from '../../../../../packages/module-kit/retry_fetch';

const SHELVES = 'Shelves';
const SHELF = 'Shelf';
const BOOK = 'Book';
// A module's adapter type is its name's last part with underscores: `modules test` finds the module's folder by it.
const OWNER = 'shelf';

function said(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

async function kept(ctx: ModuleContext): Promise<string[]> {
  const shelves = await ctx.kv.get('shelves');
  return Array.isArray(shelves) ? shelves.map(String) : [];
}

/** The vendor's answer to `path`, refused by name when it does not accept the token. */
async function asked(ctx: ModuleContext, path: string, init?: RequestInit): Promise<void> {
  const answer = await retryingFetch(ctx.fetch)(`${ctx.config.baseUrlOverride ?? ''}${path}`, init);
  if (answer.status === 401) throw new CredentialRefusedError('Shelf refused the token (401): check the credential.');
  if (!answer.ok) throw new Error(`the vendor answered ${answer.status}`);
  await answer.text();
}

function recordOf(recordType: string, recordId: string, data: Record<string, unknown>) {
  return { position: makeStablePosition({ adapterType: OWNER, recordType, recordId, data }) };
}

export const shelfModule = defineModule({
  kind: 'adapter',
  name: '@lf/shelf',
  // `bookcase` names no module: a program that still names it is told to name this one.
  manifest: { adapterType: OWNER, displayName: 'Shelf', supportedTriggers: [], introspectedSchema: true, replaces: ['bookcase'], methods: ['listEntryPoints', 'describe', 'getRelated', 'getFieldValue', 'createRecord'] },
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  create: (ctx) => ({
    adapterType: OWNER,
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    async listEntryPoints() {
      const shelves = await kept(ctx);
      const write = await ctx.kv.set('described', true).then(
        () => 'ok',
        (error: unknown) => said(error),
      );
      ctx.log.info(`shelf listEntryPoints write=${write}`);
      return [
        { typeId: SHELF, displayName: SHELF, collectionName: SHELVES, readable: true, writable: true, listenable: false, identity: 'Name' },
        ...shelves.map((name) => ({ typeId: BOOK, displayName: BOOK, collectionName: name, readable: true, writable: false, listenable: false, identity: 'Title' })),
      ];
    },
    async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
      if (typeId === META_RECORD_TYPE) {
        const shelves = await kept(ctx);
        const references = [SHELVES, ...shelves].map((name) => ({ fieldId: name, name, targetTypeId: name === SHELVES ? SHELF : BOOK, cardinality: 'many' as const, direction: 'outgoing' as const }));
        return { typeId, displayName: 'Shelf', fields: [], references };
      }
      if (typeId === SHELF) return { typeId, displayName: SHELF, references: [], fields: [{ fieldId: 'Name', displayName: 'Name', kind: 'string', required: true, writable: true }] };
      if (typeId === BOOK) return { typeId, displayName: BOOK, references: [], fields: [{ fieldId: 'Title', displayName: 'Title', kind: 'string', required: true, writable: false }] };
      return null;
    },
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async ({ position, fieldId }) => (position.identity.kind === 'stable' ? ((position.identity.data as Record<string, unknown> | undefined)?.[fieldId] ?? null) : null),
    async getRelated(input: GetRelatedInput) {
      if (input.position.recordType !== META_RECORD_TYPE) return [];
      const shelves = await kept(ctx);
      if (input.fieldId === SHELVES) return shelves.map((name) => recordOf(SHELF, name, { Name: name }));
      if (!shelves.includes(input.fieldId)) return [];
      for (const page of [1, 2]) await asked(ctx, `/books?shelf=${encodeURIComponent(input.fieldId)}&page=${page}`);
      return [recordOf(BOOK, input.fieldId, { Title: `a book on ${input.fieldId}` })];
    },
    async createRecord(input: WriteInput) {
      const name = String(input.fields.Name);
      await asked(ctx, '/shelves', { method: 'POST', body: name });
      for (;;) {
        const seen = await ctx.kv.get('shelves');
        const shelves = Array.isArray(seen) ? seen.map(String) : [];
        if (await ctx.kv.compareAndSet('shelves', seen, [...shelves.filter((shelf) => shelf !== name), name])) break;
      }
      return { adapterType: OWNER, externalId: name, recordType: SHELF, data: { Name: name } };
    },
    updateRecord: async () => {
      throw new Error('shelf updates nothing');
    },
    deleteRecord: async () => {
      throw new Error('shelf deletes nothing');
    },
  }),
});
