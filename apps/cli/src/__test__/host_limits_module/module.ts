// A module that declares one place at a time per credential and asks the host to count each web request (`hostLimits`),
// for `host_limits_component.test.ts`. It reads one collection and writes one, and sends its requests with plain fetches
// so that what the vendor sees is the host's counting and nothing of the module's own waiting:
// - reading `Items` sends two requests in turn to `<base>/item` through `ctx.fetch` and returns one record holding the
//   status of each;
// - writing a `Note` sends one request through `ctx.fetch`, then one through the global `fetch`, which names no call;
//   if that is refused, the write sends one more through `ctx.fetch` and fails with the refusal.

import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { defineModule } from '../../../../../packages/module-kit/define';

const OWNER = 'host_limits';
const ITEM = 'Item';
const NOTE = 'Note';

/** The module as it is, or without `hostLimits`, which leaves the host counting each call whole. */
export function hostLimitsModule(options: { hostLimits: boolean }) {
  return defineModule({
    kind: 'adapter',
    name: '@lf/host-limits',
    manifest: { adapterType: OWNER, displayName: 'Host limits', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'getRelated', 'getFieldValue', 'createRecord'] },
    credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
    limits: [{ scope: 'credential', concurrent: 1 }],
    ...(options.hostLimits ? { hostLimits: true as const } : {}),
    create: (ctx) => ({
      adapterType: OWNER,
      supportedTriggers: [],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [
        { typeId: ITEM, displayName: ITEM, collectionName: 'Items', readable: true, writable: false, listenable: false, identity: 'Statuses' },
        { typeId: NOTE, displayName: NOTE, collectionName: 'Notes', readable: false, writable: true, listenable: false, identity: 'Text' },
      ],
      async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
        if (typeId === META_RECORD_TYPE) {
          return {
            typeId,
            displayName: 'Host limits',
            fields: [],
            references: [
              { fieldId: 'Items', name: 'Items', targetTypeId: ITEM, cardinality: 'many', direction: 'outgoing' },
              { fieldId: 'Notes', name: 'Notes', targetTypeId: NOTE, cardinality: 'many', direction: 'outgoing' },
            ],
          };
        }
        if (typeId === ITEM) return { typeId, displayName: ITEM, references: [], fields: [{ fieldId: 'statuses', displayName: 'Statuses', kind: 'string', required: true, writable: false }] };
        if (typeId === NOTE) return { typeId, displayName: NOTE, references: [], fields: [{ fieldId: 'text', displayName: 'Text', kind: 'string', required: true, writable: true }] };
        return null;
      },
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async ({ position, fieldId }) => (position.identity.kind === 'stable' ? ((position.identity.data as Record<string, unknown> | undefined)?.[fieldId] ?? null) : null),
      async getRelated(input: GetRelatedInput) {
        if (input.position.recordType !== META_RECORD_TYPE || input.fieldId !== 'Items') return [];
        const { token } = await ctx.credential.fields();
        const base = ctx.config.baseUrlOverride ?? '';
        const first = await ctx.fetch(`${base}/item?n=1`, { headers: { Authorization: `Bearer ${token}` } });
        const second = await ctx.fetch(`${base}/item?n=2`, { headers: { Authorization: `Bearer ${token}` } });
        return [{ position: makeStablePosition({ adapterType: OWNER, recordType: ITEM, recordId: 'item', data: { Statuses: `${first.status},${second.status}` } }) }];
      },
      async createRecord(input: WriteInput) {
        const base = ctx.config.baseUrlOverride ?? '';
        const { token } = await ctx.credential.fields();
        const headers = { Authorization: `Bearer ${token}` };
        await ctx.fetch(`${base}/item?n=1`, { headers });
        try {
          await fetch(`${base}/global`, { headers });
        } catch (error) {
          // The call stays in flight a while longer, so the other credential's call meets it in flight too.
          await ctx.fetch(`${base}/item?n=2`, { headers });
          throw new Error(`the global fetch was refused: ${error instanceof Error ? error.message : String(error)}`);
        }
        const text = String(input.fields.Text);
        return { adapterType: OWNER, externalId: text, recordType: NOTE, data: { text } };
      },
      updateRecord: async () => {
        throw new Error('host-limits updates nothing');
      },
      deleteRecord: async () => {
        throw new Error('host-limits deletes nothing');
      },
    }),
  });
}
