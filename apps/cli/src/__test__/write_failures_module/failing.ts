// A module whose every write fails, the way the text it is handed says:
// `not applied` (the vendor refused it), `maybe` (its answer was lost) or
// `refused` (the vendor refused the credential). One record type, `Note`,
// written through its `Notes`.

// A module of its own, so its names never meet another fake's in the type-check.
export {};

const { join } = require('node:path');

const MODULE_KIT = process.env.LF_TEST_MODULE_KIT;
if (MODULE_KIT === undefined) throw new Error('LF_TEST_MODULE_KIT names the module kit');
const { defineModule } = require(join(MODULE_KIT, 'define.ts'));
const { CredentialRefusedError } = require(join(MODULE_KIT, 'adapter_protocol.ts'));
const { WriteMayHaveAppliedError, WriteNotAppliedError } = require(join(MODULE_KIT, 'write_outcome.ts'));

const note = {
  typeId: 'note',
  displayName: 'Note',
  fields: [{ fieldId: 'text', displayName: 'Text', kind: 'string', writable: true, required: false }],
  references: [],
};

function failWrite({ fields }: { fields: Record<string, unknown> }): never {
  const text = fields.Text ?? fields.text;
  if (text === 'not applied') throw new WriteNotAppliedError('the vendor refused the note');
  if (text === 'maybe') throw new WriteMayHaveAppliedError('the answer to the note was lost');
  if (text === 'refused') throw new CredentialRefusedError('the vendor refused the token');
  throw new Error(`failing writes nothing: ${JSON.stringify(fields)}`);
}

module.exports = defineModule({
  kind: 'adapter',
  name: 'failing',
  credentials: [],
  protocolMinor: 6,
  manifest: { adapterType: 'failing', displayName: 'Failing', supportedTriggers: [], methods: [] },
  create: () => ({
    adapterType: 'failing',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [{ typeId: 'note', displayName: 'Note', collectionName: 'Notes', readable: true, writable: true }],
    describe: async (typeId: string) => (String(typeId).toLowerCase() === 'note' ? note : null),
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    createRecord: failWrite,
    updateRecord: failWrite,
    deleteRecord: failWrite,
  }),
});
