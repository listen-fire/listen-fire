// A module that keeps state, for the tests of module state in listen-fire:
// each method does one thing with `ctx.kv`, and says what the host answered in
// its log, so a test reads what each kind of call was lent.

import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, makeStablePosition, type GetRelatedInput, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { defineModule, type ModuleContext, type PollEdgeInput } from '../../../define';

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
    case 'key':
      await ctx.kv.set('k'.repeat(count), 1);
      return;
    case 'big':
      await ctx.kv.set('big', 'x'.repeat(count));
      return;
    case 'swap':
      // A swap of an absent key: the value's size is what the host checks.
      await ctx.kv.compareAndSet('swap', undefined, 'x'.repeat(count));
      return;
    case 'cas': {
      // A swap whose expected value is present and differs: it answers false and the stored value stays.
      await ctx.kv.set('cas', 'first');
      const swapped = await ctx.kv.compareAndSet('cas', 'other', 'second');
      await ctx.kv.set('note/cas', `swapped=${swapped} stored=${String(await ctx.kv.get('cas'))}`);
      return;
    }
    case 'respelled': {
      // A swap whose expected value is the stored one spelled otherwise (its members in another order): both hosts compare as JSON, so it lands.
      await ctx.kv.set('respelled', { b: 1, a: 2 });
      const swapped = await ctx.kv.compareAndSet('respelled', { a: 2, b: 1 }, 'second');
      await ctx.kv.set('note/respelled', `swapped=${swapped} stored=${String(await ctx.kv.get('respelled'))}`);
      return;
    }
    case 'many':
      for (let at = 0; at < count; at++) await ctx.kv.set(`many/${at}`, at);
      return;
    case 'late':
      // The write starts after the host's limit on the call and the answer after the write, so the call is the one that timed out, and the write is made with a handle the host has closed. It goes where `getRelated` lists, so a write that landed would show.
      await new Promise<void>((answered) => {
        setTimeout(async () => {
          const result = await ctx.kv.set('note/late', true).then(
            () => 'ok',
            (error: unknown) => said(error),
          );
          ctx.log.info(`keeper late write=${result}`);
          answered();
        }, count);
      });
      return;
    case 'slow':
      // A write in flight for `count` ms: the note is kept at the end, and the log says so once per write made.
      await new Promise((waited) => setTimeout(waited, count));
      await ctx.kv.set(`note/${text}`, text);
      ctx.log.info(`keeper slow write=${text}`);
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
  manifest: { adapterType: 'keeper', displayName: 'Keeper', supportedTriggers: ['poll'], methods: ['listEntryPoints', 'describe', 'getRelated', 'createRecord', 'checkInbound', 'poll', 'iterateRelatedPage'] },
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  // A listen on Notes is polled, which is the one way a run starts inside a process that outlives it: `serve` polls, the poll's arrival fires the listen's function, and the function writes with state lent.
  protocolMinor: 6,
  poll: { intervalSeconds: 1 },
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
      return [{ typeId: NOTE, displayName: NOTE, collectionName: NOTES, readable: true, writable: true, listenable: true, delivery: 'polled', pollEverySeconds: 1, cursor: true, identity: 'Text' }];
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
    // Two pages, each counting a read, so a test sees what each page was lent.
    async iterateRelatedPage(input: GetRelatedInput, cursor?: unknown) {
      if (input.position.recordType !== META_RECORD_TYPE || input.fieldId !== NOTES) return { items: [] };
      const reads = await countedRead(ctx);
      return { items: [noteOf('reads', `reads=${reads}`)], ...(cursor === undefined ? { nextCursor: 'more' } : {}) };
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
    // The first poll only sets the cursor; the second brings one note; later ones bring none.
    async poll(input: PollEdgeInput) {
      const polls = typeof input.cursor === 'number' ? input.cursor : 0;
      const arrivals =
        polls === 1
          ? [{ edge: NOTES, identity: 'polled', landing: { recordId: 'polled', recordType: NOTE, fields: { Text: 'polled' } }, occurredAt: new Date().toISOString() }]
          : [];
      return { arrivals, cursor: polls + 1 };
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
