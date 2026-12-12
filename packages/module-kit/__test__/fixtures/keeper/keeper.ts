// A module that keeps state, for the tests of module state in listen-fire:
// each method does one thing with `ctx.kv`, and says what the host answered in
// its log, so a test reads what each kind of call was lent.

import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { defineModule, type ModuleContext } from '../../../define';

const NOTES = 'Notes';
const NOTE = 'Note';

function said(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Read, add one and write back, again when another writer got there first. */
async function countedRead(ctx: ModuleContext): Promise<number> {
  for (;;) {
    const seen = await ctx.kv.get('reads');
    const reads = typeof seen === 'number' ? seen : 0;
    if (await ctx.kv.compareAndSet('reads', seen, reads + 1)) return reads + 1;
  }
}

function noteOf(recordId: string, text: string) {
  return { position: makeStablePosition({ adapterType: 'keeper', recordType: NOTE, recordId, data: { text } }) };
}

async function written(ctx: ModuleContext, text: string): Promise<void> {
  const [kind, argument] = text.split(':', 2);
  const count = Number(argument);
  switch (kind) {
    case 'seen':
      await ctx.kv.set('seen', argument);
      return;
    case 'big':
      await ctx.kv.set('big', 'x'.repeat(count));
      return;
    case 'many':
      for (let at = 0; at < count; at++) await ctx.kv.set(`many/${at}`, at);
      return;
    case 'late':
      // The write starts after the host's limit on the call and the answer after the write, so the call is the one that timed out, and the write is made with a handle the host has closed.
      await new Promise<void>((answered) => {
        setTimeout(async () => {
          const result = await ctx.kv.set('late', true).then(
            () => 'ok',
            (error: unknown) => said(error),
          );
          ctx.log.info(`keeper late write=${result}`);
          answered();
        }, count);
      });
      return;
    default: {
      const reads = await ctx.kv.get('reads');
      await ctx.kv.set(`note/${typeof reads === 'number' ? reads : 0}`, text);
    }
  }
}

export const keeperModule = defineModule({
  kind: 'adapter',
  name: '@lf/keeper',
  manifest: { adapterType: 'keeper', displayName: 'Keeper', supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'getRelated', 'createRecord', 'checkInbound'] },
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  inbound: { providerKey: 'keeper', scheme: 'module', secretIssuedBy: 'provider' },
  create: (ctx) => ({
    adapterType: 'keeper',
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    async listEntryPoints() {
      const seen = await ctx.kv.get('seen');
      const write = await ctx.kv.set('checked', true).then(
        () => 'ok',
        (error: unknown) => said(error),
      );
      ctx.log.info(`keeper listEntryPoints read=${JSON.stringify(seen) ?? 'undefined'} write=${write}`);
      return [{ typeId: NOTE, displayName: NOTE, collectionName: NOTES, readable: true, writable: true }];
    },
    async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
      if (typeId === META_RECORD_TYPE) {
        return { typeId, displayName: 'Keeper', fields: [], references: [{ fieldId: NOTES, name: NOTES, targetTypeId: NOTE, cardinality: 'many', direction: 'outgoing' }] };
      }
      if (typeId !== NOTE) return null;
      return { typeId, displayName: NOTE, references: [], fields: [{ fieldId: 'text', displayName: 'Text', kind: 'string', required: true, writable: true }] };
    },
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async ({ position }) => (position.identity.kind === 'stable' ? ((position.identity.data as { text?: string } | undefined)?.text ?? null) : null),
    async getRelated(input: GetRelatedInput) {
      if (input.position.recordType !== META_RECORD_TYPE || input.fieldId !== NOTES) return [];
      const reads = await countedRead(ctx);
      const kept = await ctx.kv.list('note/');
      return [...kept.map((entry) => noteOf(entry.key, String(entry.value))), noteOf('reads', `reads=${reads}`)];
    },
    async createRecord(input: WriteInput) {
      // A program names a field by its display name, as the checker shows it.
      const text = String(input.fields.Text);
      await written(ctx, text);
      return { adapterType: 'keeper', externalId: text, recordType: NOTE, data: { text } };
    },
    updateRecord: async () => {
      throw new Error('keeper updates nothing');
    },
    deleteRecord: async () => {
      throw new Error('keeper deletes nothing');
    },
    async checkInbound() {
      const read = await ctx.kv.get('seen').then(
        () => 'ok',
        (error: unknown) => said(error),
      );
      ctx.log.info(`keeper checkInbound read=${read}`);
      return { outcome: 'accepted' as const, events: [] };
    },
  }),
});
