// A companies system for the judge tests: `Companies`, whose identity is a
// fuzzy key on the name, so any write of a company the rules cannot match
// exactly goes to the judge. It holds two companies with near names, and
// answers both as candidates for any name. What it holds is kept in the JSON
// file named by LF_TEST_COMPANIES_STATE; every create and update it is asked
// for is appended to the log named by LF_TEST_COMPANIES_CALLS. When
// LF_TEST_COMPANIES_EXACT holds JSON, the second company is answered with it
// as its `exact` (the target's own verdict), so a test can mark a near name
// exact, or send a value that is no boolean.

// A module of its own, so its names never meet another fake's in the type-check.
export {};

const { appendFileSync, existsSync, readFileSync, writeFileSync } = require('node:fs');
const { join } = require('node:path');

const MODULE_KIT = process.env.LF_TEST_MODULE_KIT;
if (MODULE_KIT === undefined) throw new Error('LF_TEST_MODULE_KIT names the module kit');
const { defineModule } = require(join(MODULE_KIT, 'define.ts'));

const STATE = process.env.LF_TEST_COMPANIES_STATE;
const CALLS = process.env.LF_TEST_COMPANIES_CALLS;
if (STATE === undefined || CALLS === undefined) throw new Error('LF_TEST_COMPANIES_STATE and LF_TEST_COMPANIES_CALLS name the files the module keeps');

interface Company {
  id: string;
  Name: string;
  Domain: string | null;
}

const SEED: Company[] = [
  { id: 'co-1', Name: 'Acme Holdings', Domain: 'acme-holdings.example' },
  { id: 'co-2', Name: 'Acme Industries', Domain: 'acme.example' },
];

const readState = (): Company[] => (existsSync(STATE) ? JSON.parse(readFileSync(STATE, 'utf8')) : structuredClone(SEED));
const writeState = (state: Company[]): void => writeFileSync(STATE, JSON.stringify(state, null, 2));
const log = (entry: Record<string, unknown>): void => appendFileSync(CALLS, `${JSON.stringify(entry)}\n`);

const companyType = {
  typeId: 'Company',
  displayName: 'Company',
  fields: [
    { fieldId: 'Name', displayName: 'Name', kind: 'string', writable: true, required: false },
    { fieldId: 'Domain', displayName: 'Domain', kind: 'string', writable: true, required: false },
  ],
  references: [],
  uniquenessConstraints: { any: [{ all: [{ field: 'Name', fuzzy: true }] }] },
};

const EXACT = process.env.LF_TEST_COMPANIES_EXACT;
const exactOf = (company: Company): { exact?: unknown } => (EXACT !== undefined && company.id === 'co-2' ? { exact: JSON.parse(EXACT) } : {});

const dataOf = (company: Company) => ({ Name: company.Name, Domain: company.Domain });

module.exports = defineModule({
  kind: 'adapter',
  name: 'companies',
  credentials: [],
  protocolMinor: 6,
  manifest: { adapterType: 'companies', displayName: 'Companies', supportedTriggers: [], methods: [] },
  create: () => ({
    adapterType: 'companies',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [{ typeId: 'Company', displayName: 'Company', collectionName: 'Companies', readable: true, writable: true }],
    describe: async (typeId: string) => (String(typeId).toLowerCase() === 'company' ? companyType : null),
    resolveEntity: async () => ({
      candidates: readState().map((company) => ({ adapterType: 'companies', externalId: company.id, data: dataOf(company), ...exactOf(company) })),
    }),
    readRecord: async ({ externalId }: { externalId: string }) => {
      const held = readState().find((c) => c.id === externalId);
      return held === undefined ? null : dataOf(held);
    },
    getFieldValue: async ({ position, fieldId }: { position: { identity: { recordId?: string; data?: Record<string, unknown> } }; fieldId: string }) => {
      const held = readState().find((c) => c.id === position.identity.recordId);
      const fields: Record<string, unknown> = held === undefined ? (position.identity.data ?? {}) : dataOf(held);
      return fields[fieldId] ?? null;
    },
    getRelated: async () => [],
    createRecord: async ({ recordType, fields }: { recordType: string; fields: Record<string, unknown> }) => {
      const state = readState();
      const company: Company = { id: `co-${state.length + 1}`, Name: String(fields.Name ?? ''), Domain: typeof fields.Domain === 'string' ? fields.Domain : null };
      state.push(company);
      writeState(state);
      log({ method: 'createRecord', recordType, externalId: company.id, fields });
      return { adapterType: 'companies', externalId: company.id, recordType, data: dataOf(company) };
    },
    updateRecord: async ({ externalId, recordType, fields }: { externalId: string; recordType: string; fields: Record<string, unknown> }) => {
      const state = readState();
      const company = state.find((c) => c.id === externalId);
      if (company === undefined) return { notFound: true };
      if (typeof fields.Name === 'string') company.Name = fields.Name;
      if (typeof fields.Domain === 'string') company.Domain = fields.Domain;
      writeState(state);
      log({ method: 'updateRecord', recordType, externalId, fields });
      return { adapterType: 'companies', externalId, recordType, data: dataOf(company), association: 'none' };
    },
    deleteRecord: async () => {
      throw new Error('companies deletes nothing');
    },
  }),
});
