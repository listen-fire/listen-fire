// A deals system that refuses writes, for the refusal tests: `Deals` (readable,
// writable, declaring two refusals) and `Requests` (writable, declaring none).
// What it holds is kept in the JSON file named by LF_TEST_DEALS_STATE, so a run
// resumed in a new process sees it; every create and update it is asked for is
// appended to the log named by LF_TEST_DEALS_CALLS, with how it was answered.

// A module of its own, so its names never meet another fake's in the type-check.
export {};

const { appendFileSync, existsSync, readFileSync, writeFileSync } = require('node:fs');
const { join } = require('node:path');

const MODULE_KIT = process.env.LF_TEST_MODULE_KIT;
if (MODULE_KIT === undefined) throw new Error('LF_TEST_MODULE_KIT names the module kit');
const { defineModule } = require(join(MODULE_KIT, 'define.ts'));
const { WriteMayHaveAppliedError, WriteRefusedError } = require(join(MODULE_KIT, 'write_outcome.ts'));

const STATE = process.env.LF_TEST_DEALS_STATE;
const CALLS = process.env.LF_TEST_DEALS_CALLS;
if (STATE === undefined || CALLS === undefined) throw new Error('LF_TEST_DEALS_STATE and LF_TEST_DEALS_CALLS name the files the module keeps');

interface Deal {
  id: string;
  Name: string;
  Stage: string;
  /** The legal hold the deal is under, until it is lifted. */
  hold?: { Rule: string; Until: string };
  /** Whether the hold lifts after it has refused once. */
  liftsAfterRefusing?: boolean;
}

interface State {
  deals: Deal[];
  requests: Array<{ id: string; Deal: string; Rule: string }>;
}

const SEED: State = {
  deals: [
    { id: 'deal-1', Name: 'Acme', Stage: 'Lost' },
    { id: 'deal-2', Name: 'Vireo', Stage: 'Open', hold: { Rule: 'NDA-7', Until: '2027-01-31' } },
    { id: 'deal-3', Name: 'Orbit', Stage: 'Open', hold: { Rule: 'NDA-9', Until: '2027-02-28' }, liftsAfterRefusing: true },
    { id: 'deal-4', Name: 'Kestrel', Stage: 'Open' },
  ],
  requests: [],
};

const readState = (): State => (existsSync(STATE) ? JSON.parse(readFileSync(STATE, 'utf8')) : structuredClone(SEED));
const writeState = (state: State): void => writeFileSync(STATE, JSON.stringify(state, null, 2));
const log = (entry: Record<string, unknown>): void => appendFileSync(CALLS, `${JSON.stringify(entry)}\n`);

const dealType = {
  typeId: 'Deal',
  displayName: 'Deal',
  fields: [
    { fieldId: 'Name', displayName: 'Name', kind: 'string', writable: true, required: false },
    { fieldId: 'Stage', displayName: 'Stage', kind: 'string', writable: true, required: false },
  ],
  references: [],
  refusals: [
    { kind: 'LegalHold', description: 'A legal rule blocks this change.', fields: { Rule: { kind: 'string' }, Until: { kind: 'date' } } },
    { kind: 'InvalidTransition', description: 'The deal cannot move between these stages.', fields: { From: { kind: 'string' }, To: { kind: 'string' } } },
  ],
};

const requestType = {
  typeId: 'Request',
  displayName: 'Request',
  fields: [
    { fieldId: 'Deal', displayName: 'Deal', kind: 'string', writable: true, required: false },
    { fieldId: 'Rule', displayName: 'Rule', kind: 'string', writable: true, required: false },
  ],
  references: [],
};

const refusedKind = (error: object): string => {
  const refusal: unknown = Reflect.get(error, 'refusal');
  return typeof refusal === 'object' && refusal !== null ? String(Reflect.get(refusal, 'kind')) : '';
};

const positionOf = (deal: Deal) => ({
  adapterType: 'deals',
  recordType: 'Deal',
  identity: { kind: 'stable', recordId: deal.id, data: { Name: deal.Name, Stage: deal.Stage } },
});

/** The state machine, on any write of a deal: a refusal, or nothing (the write lands). */
function refuseWrite(state: State, deal: Deal, fields: Record<string, unknown>): never | undefined {
  if (deal.hold !== undefined) {
    const { Rule, Until } = deal.hold;
    if (deal.liftsAfterRefusing === true) {
      delete deal.hold;
      writeState(state);
    }
    throw new WriteRefusedError({ kind: 'LegalHold', message: `deal ${deal.Name} is under legal hold ${Rule}`, fields: { Rule, Until } });
  }
  const stage = fields.Stage;
  if (deal.Stage === 'Lost' && stage === 'Won') {
    throw new WriteRefusedError({ kind: 'InvalidTransition', message: `deal ${deal.Name} cannot move from Lost to Won`, fields: { From: 'Lost', To: 'Won' } });
  }
  if (deal.Name === 'Kestrel' && stage === 'Frozen') {
    throw new WriteRefusedError({ kind: 'Frozen', message: 'deal Kestrel is frozen', fields: {} });
  }
  if (deal.Name === 'Kestrel' && stage === 'Maybe') throw new WriteMayHaveAppliedError('the answer to the Kestrel write was lost');
  return undefined;
}

/** A stage that lands with warnings: the write succeeds, and the answer says what the module left out. */
const warningsFor = (stage: unknown): { warnings?: string[] } =>
  stage === 'Warned' ? { warnings: ['the stage was kept, the owner was not', 'the close date was rounded to the month'] } : {};

module.exports = defineModule({
  kind: 'adapter',
  name: 'deals',
  credentials: [],
  protocolMinor: 6,
  manifest: { adapterType: 'deals', displayName: 'Deals', supportedTriggers: [], methods: [] },
  create: () => ({
    adapterType: 'deals',
    supportedTriggers: [],
    runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
    listEntryPoints: async () => [
      { typeId: 'Deal', displayName: 'Deal', collectionName: 'Deals', readable: true, writable: true },
      { typeId: 'Request', displayName: 'Request', collectionName: 'Requests', readable: false, writable: true },
    ],
    describe: async (typeId: string) => (String(typeId).toLowerCase() === 'deal' ? dealType : String(typeId).toLowerCase() === 'request' ? requestType : null),
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async ({ position, fieldId }: { position: { identity: { recordId?: string; data?: Record<string, unknown> } }; fieldId: string }) => {
      const held = readState().deals.find((d) => d.id === position.identity.recordId);
      const fields: Record<string, unknown> = held === undefined ? (position.identity.data ?? {}) : { Name: held.Name, Stage: held.Stage };
      return fields[fieldId] ?? null;
    },
    getRelated: async ({ fieldId }: { fieldId: string }) => (fieldId === 'Deals' ? readState().deals.map(positionOf) : []).map((position) => ({ position })),
    createRecord: async ({ recordType, fields }: { recordType: string; fields: Record<string, unknown> }) => {
      const state = readState();
      if (recordType === 'Deal') throw new Error('this module creates no deals');
      const request = { id: `request-${state.requests.length + 1}`, Deal: String(fields.Deal ?? ''), Rule: String(fields.Rule ?? '') };
      state.requests.push(request);
      writeState(state);
      log({ method: 'createRecord', recordType, fields, outcome: 'landed' });
      return { adapterType: 'deals', externalId: request.id, recordType, data: { Deal: request.Deal, Rule: request.Rule } };
    },
    updateRecord: async ({ externalId, recordType, fields }: { externalId: string; recordType: string; fields: Record<string, unknown> }) => {
      const state = readState();
      const deal = state.deals.find((d) => d.id === externalId);
      if (deal === undefined) return { notFound: true };
      const entry = { method: 'updateRecord', recordType, externalId, name: deal.Name, fields };
      try {
        refuseWrite(state, deal, fields);
      } catch (error) {
        log({ ...entry, outcome: typeof error === 'object' && error !== null && error instanceof WriteRefusedError ? `refused ${refusedKind(error)}` : 'failed' });
        throw error;
      }
      if (typeof fields.Stage === 'string') deal.Stage = fields.Stage;
      writeState(state);
      log({ ...entry, outcome: 'landed' });
      return { adapterType: 'deals', externalId, recordType, data: { Name: deal.Name, Stage: deal.Stage }, association: 'none', ...warningsFor(fields.Stage) };
    },
    deleteRecord: async () => {
      throw new Error('deals deletes nothing');
    },
  }),
});
