// A notes module that keeps state and asks for it where it should not: its
// `awaitKeys`, which a host calls while it judges an arrival, tries to read a
// key and says in its log what the host answered.

import { BASE_RUNTIME_CAPABILITIES, type SchemaTypeDescriptor } from 'engine-contracts';

import { defineModule } from '../../../../module-kit/define';

export const awaiterModule = defineModule({
  kind: 'adapter',
  name: '@lf/awaiter',
  manifest: {
    adapterType: 'awaiter',
    displayName: 'Awaiter',
    description: 'A notes service whose key check asks for module state.',
    supportedTriggers: ['webhook'],
    methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord', 'awaitKeys'],
    declaredCredentials: ['awaiter'],
    introspectedSchema: true,
  },
  credentials: [{ name: 'awaiter', kind: 'static', fields: [{ name: 'book' }] }],
  create: (ctx) => ({
    adapterType: 'awaiter',
    supportedTriggers: ['webhook'],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [
      { typeId: 'Note', displayName: 'Note', readable: true, writable: true, listenable: true, delivery: 'connection' },
      { typeId: 'Comment', displayName: 'Comment', readable: false, writable: false },
    ],
    describe: async (typeId: string): Promise<SchemaTypeDescriptor | null> => {
      if (typeId === 'Comment') {
        const fields = ['Id', 'Body'].map((name) => ({ fieldId: name, displayName: name, kind: 'string' as const, writable: false, required: false }));
        return { typeId, displayName: 'Comment', fields, references: [] };
      }
      if (typeId !== 'Note') return null;
      return {
        typeId: 'Note',
        displayName: 'Note',
        fields: [{ fieldId: 'Title', displayName: 'Title', kind: 'string' as const, writable: true, required: false }],
        references: [{ fieldId: 'Comments', name: 'Comments', targetTypeId: 'Comment', cardinality: 'many' as const, direction: 'outgoing' as const, readable: false, listenable: true, identity: 'Id' }],
      };
    },
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    createRecord: async ({ recordType, fields }) => ({ adapterType: 'awaiter', externalId: 'made', recordType, data: { ...fields } }),
    updateRecord: async () => {
      throw new Error('not used');
    },
    deleteRecord: async () => {
      throw new Error('not used');
    },
    arrivals: {
      awaitKeys: async ({ heads }) => {
        const read = await ctx.kv.get('anything').then(
          () => 'lent',
          (error: unknown) => (error instanceof Error ? error.message : String(error)),
        );
        ctx.log.info(`awaiter awaitKeys state=${read}`);
        return heads.map((head) => ({ key: `note:${head.recordId}` }));
      },
    },
  }),
});
