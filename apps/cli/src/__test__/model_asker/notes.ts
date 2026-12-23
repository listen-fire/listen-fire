// An adapter whose every write asks the host's models role twice inside the one call, one ask after the other,
// so a test sees what each ask carries of the step's budget and what becomes of a second ask past it. A refused
// ask is let through: the call fails with it.

import { BASE_RUNTIME_CAPABILITIES, type SchemaTypeDescriptor, type WriteInput } from 'engine-contracts';

import { defineModule } from '../../../../../packages/module-kit/define';

const NOTE = 'Note';

export const notesModule = defineModule({
  kind: 'adapter',
  name: '@acme/notes',
  manifest: {
    adapterType: 'notes',
    displayName: 'Notes',
    description: 'A notes service whose writes ask a model twice.',
    supportedTriggers: [],
    methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
    declaredCredentials: ['notes'],
    introspectedSchema: true,
  },
  credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
  create: (ctx) => ({
    adapterType: 'notes',
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [{ typeId: NOTE, displayName: NOTE, readable: true, writable: true, listenable: false }],
    async describe(typeId: string): Promise<SchemaTypeDescriptor | null> {
      return typeId === NOTE ? { typeId, displayName: NOTE, references: [], fields: [{ fieldId: 'Title', displayName: 'Title', kind: 'string', required: false, writable: true }] } : null;
    },
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    async createRecord(input: WriteInput) {
      const title = String(input.fields.Title);
      const first = await ctx.models.chat({ label: 'notes.first', system: 'Name it', userMessage: title });
      const second = await ctx.models.chat({ label: 'notes.second', system: 'Name it', userMessage: title });
      return { adapterType: 'notes', externalId: title, recordType: NOTE, data: { Title: `${first} / ${second}` } };
    },
    updateRecord: async () => {
      throw new Error('nothing to update');
    },
    deleteRecord: async () => {
      throw new Error('nothing to delete');
    },
  }),
});
