// A process module that asks the host's models door when a note is written and keeps what the door said (an answer,
// or its refusal) in its kv, for `models_door_tokens.test.ts`. Its adapter type is the package's bare name, hyphen
// and all (`alpha-sync`), which the kit also lets an adapter answer to, so it differs from the package's slug
// (`alpha_sync`).

import { BASE_RUNTIME_CAPABILITIES, META_RECORD_TYPE, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { defineModule } from '../../../../../packages/module-kit/define';

const NOTE = 'Note';

/** The module `@acme/<name>-sync`, answering to `<name>-sync`. */
export function askingModule(name: string) {
  const adapterType = `${name}-sync`;
  return defineModule({
    kind: 'adapter',
    name: `@acme/${adapterType}`,
    manifest: { adapterType, displayName: adapterType, supportedTriggers: [], methods: ['listEntryPoints', 'describe', 'getRelated', 'getFieldValue', 'createRecord'] },
    credentials: [],
    create: (ctx) => ({
      adapterType,
      supportedTriggers: [],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [{ typeId: NOTE, displayName: NOTE, collectionName: 'Notes', readable: false, writable: true, listenable: false, identity: 'Text' }],
      async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
        if (typeId === META_RECORD_TYPE) {
          return { typeId, displayName: adapterType, fields: [], references: [{ fieldId: 'Notes', name: 'Notes', targetTypeId: NOTE, cardinality: 'many', direction: 'outgoing' }] };
        }
        if (typeId === NOTE) return { typeId, displayName: NOTE, references: [], fields: [{ fieldId: 'text', displayName: 'Text', kind: 'string', required: true, writable: true }] };
        return null;
      },
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      async createRecord(input: WriteInput) {
        const text = String(input.fields.Text);
        try {
          await ctx.kv.set('asked', `ANSWERED ${await ctx.models.chat({ label: 'asking', system: 'Name it', userMessage: text })}`);
        } catch (error) {
          await ctx.kv.set('asked', `REFUSED ${error instanceof Error ? error.message : String(error)}`);
        }
        return { adapterType, externalId: text, recordType: NOTE, data: { text } };
      },
      updateRecord: async () => {
        throw new Error('nothing to update');
      },
      deleteRecord: async () => {
        throw new Error('nothing to delete');
      },
    }),
  });
}
