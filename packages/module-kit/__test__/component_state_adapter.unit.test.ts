// A component that keeps state, loaded as an adapter module: each call of it
// is lent its credential's state by its method and where it is made, and the
// component never sees the state id. The kit keeper
// (__test__/fixtures/keeper) keeps a count of its reads and a note in the
// state it is lent.

import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

import { META_RECORD_TYPE, makeStablePosition } from 'engine-contracts';
import type { GetRelatedInput, SourcePosition } from 'engine-contracts';

import { loadComponent, loadComponentModule, refusedUpdateFields, updateLands } from '../component_host';
import * as stateHost from '../component_state_host';
import type { CredentialFields, ModuleCredential, ModuleLog } from '../define';
import { adapterInProcess, refusingFiles, refusingKv } from '../in_process';
import { memoryModuleState } from '../module_state';
import type { ModuleStateStore } from '../module_state';
import { inCallOrigin } from '../state_lending';

jest.setTimeout(180_000);

const TENANT = 't';
const MODULE = '@lf/keeper';
const REPO = path.resolve(__dirname, '../../..');
const DECLARED = { package: MODULE, capabilities: ['state'] };

function keptLog(): ModuleLog & { lines: string[] } {
  const lines: string[] = [];
  const keep = (message: string) => void lines.push(message);
  return { lines, debug: keep, info: keep, warn: keep, error: keep };
}

async function built(script: string): Promise<string> {
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(REPO, script)]);
  return stdout.trim();
}

let keeperWasm: string;
const airtableWasm = path.join(REPO, 'modules/airtable/dist/airtable.wasm');

beforeAll(async () => {
  keeperWasm = await built('packages/module-kit/__test__/fixtures/keeper/build.mjs');
});

afterEach(() => jest.restoreAllMocks());

/** A credential over a map the test reads back. */
function credentialOver(fields: Map<string, string>, name = 'c'): ModuleCredential {
  return {
    name,
    fields: async () => Object.fromEntries(fields),
    update: async (changed: CredentialFields) => {
      for (const [field, value] of Object.entries(changed)) fields.set(field, value);
    },
  };
}

const notes: GetRelatedInput = {
  position: makeStablePosition({ adapterType: 'keeper', recordType: META_RECORD_TYPE, recordId: 'root' }),
  fieldId: 'Notes',
  direction: 'outgoing',
};

interface Setup {
  /** Default: a credential named c with a token and the state id s1. */
  fields?: Map<string, string>;
  credentialName?: string;
  moduleState?: ModuleStateStore | null;
  constructionArgs?: Record<string, string>;
}

async function adapterOver(setup: Setup = {}) {
  const log = keptLog();
  const options = { declared: DECLARED, log };
  const definition = await loadComponentModule(keeperWasm, options);
  const fields = setup.fields ?? new Map([['token', 't'], ['lf_state_id', 's1']]);
  const raw = setup.moduleState === null ? undefined : (setup.moduleState ?? memoryModuleState());
  const { adapter } = adapterInProcess(definition, {
    tenant: TENANT,
    credential: credentialOver(fields, setup.credentialName),
    log,
    files: refusingFiles('no files here'),
    kv: refusingKv('no kv here'),
    validateResults: true,
    ...(setup.constructionArgs !== undefined ? { constructionArgs: setup.constructionArgs } : {}),
    ...(raw !== undefined ? { moduleState: raw } : {}),
  });
  return { adapter, log, options, definition, raw };
}

const lastNote = (related: ReadonlyArray<{ position: SourcePosition }>) => {
  const last = related[related.length - 1];
  const data: unknown = last?.position.identity.kind === 'stable' ? last.position.identity.data : undefined;
  return typeof data === 'object' && data !== null ? Reflect.get(data, 'text') : undefined;
};

describe('a call is lent the state of its credential, by where it is made', () => {
  it('two calls inside a run read the state the first left', async () => {
    const { adapter } = await adapterOver();
    await inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated(notes));
    const second = await inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated(notes));
    expect(lastNote(second)).toBe('reads=2');
  });

  it('a call whose origin nobody gave is refused, naming its method', async () => {
    const { adapter } = await adapterOver();
    await expect(adapter.getRelated(notes)).rejects.toThrow('this host did not say where the "getRelated" call is made, so it lends no module state');
  });

  it('an arrival judged while a run is in flight on the same adapter is lent nothing, and the run is lent its state', async () => {
    const { adapter } = await adapterOver();
    const run = inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated(notes));
    const arrival = inCallOrigin({ kind: 'arrival' }, () => adapter.getRelated(notes));
    await expect(arrival).rejects.toThrow('module state is not lent while an arrival is judged');
    expect(lastNote(await run)).toBe('reads=1');
  });

  it('a call started inside a run and awaited after it is still the run', async () => {
    const { adapter } = await adapterOver();
    const started = inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated(notes));
    await new Promise((done) => setTimeout(done, 20));
    expect(lastNote(await started)).toBe('reads=1');
  });

  it('a command outside a run is lent a read, and its write is refused in the lender\'s words', async () => {
    const { adapter, log } = await adapterOver();
    await inCallOrigin({ kind: 'command' }, () => adapter.listEntryPoints());
    expect(log.lines).toContain('keeper listEntryPoints read=undefined write=module state is read only in a "listEntryPoints" call');
  });

  it('a credential with no state id keeps no module state', async () => {
    const { adapter } = await adapterOver({ fields: new Map([['token', 't']]) });
    await expect(inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated(notes))).rejects.toThrow(
      'credential "c" has no state id, so it keeps no module state: the host that keeps the credential gives it one, in its field lf_state_id',
    );
  });

  it('a call that carries no credential has no module state', async () => {
    const { adapter } = await adapterOver({ credentialName: '', fields: new Map() });
    await expect(inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated(notes))).rejects.toThrow('this call carries no credential, so it has no module state');
  });

  it('a host that gave no store lends none', async () => {
    const { adapter } = await adapterOver({ moduleState: null });
    await expect(inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated(notes))).rejects.toThrow('this host keeps no module state');
  });

  it('two credentials with their own state ids keep their own state', async () => {
    const raw = memoryModuleState();
    const one = await adapterOver({ moduleState: raw, fields: new Map([['token', 't'], ['lf_state_id', 's1']]) });
    const two = await adapterOver({ moduleState: raw, fields: new Map([['token', 't'], ['lf_state_id', 's2']]) });
    await inCallOrigin({ kind: 'run', runId: 'r1' }, () => one.adapter.getRelated(notes));
    await inCallOrigin({ kind: 'run', runId: 'r1' }, () => one.adapter.getRelated(notes));
    expect(lastNote(await inCallOrigin({ kind: 'run', runId: 'r2' }, () => two.adapter.getRelated(notes)))).toBe('reads=1');
    expect(lastNote(await inCallOrigin({ kind: 'run', runId: 'r1' }, () => one.adapter.getRelated(notes)))).toBe('reads=3');
  });
});

describe('the component never sees the state id, and no name it is sent chooses the state', () => {
  it('the credential in the envelope is the credential without lf_state_id, whatever the case', async () => {
    const { adapter, options } = await adapterOver({ fields: new Map([['token', 't'], ['lf_state_id', 's1'], ['LF_State_Id', 'x']]) });
    const component = await loadComponent(keeperWasm, options);
    const call = jest.spyOn(component, 'call');
    await inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated(notes));
    expect(call).toHaveBeenCalledTimes(1);
    const sent: unknown = call.mock.calls[0]?.[1].envelope.credential;
    expect(sent).toEqual({ name: 'c', fields: { token: 't' } });
  });

  it('a params or settings value naming another state id changes nothing about which state is lent', async () => {
    const raw = memoryModuleState();
    const { adapter } = await adapterOver({ moduleState: raw, constructionArgs: { lf_state_id: 'other', region: 'eu' } });
    const naming = { lf_state_id: 'other', stateId: 'other', settings: { lf_state_id: 'other' } };
    await inCallOrigin({ kind: 'run', runId: 'r1' }, () => adapter.getRelated({ ...notes, ...naming }));
    const at = (stateId: string) => ({ tenant: TENANT, stateId, module: MODULE });
    expect((await raw.entries(at('s1'), '', undefined)).entries.map((entry) => entry.key)).toEqual(['reads']);
    expect((await raw.entries(at('other'), '', undefined)).entries).toEqual([]);
  });
});

describe('a credential update answered by a call', () => {
  it('lands unless both the id the call was sent and the stored id are set and differ', () => {
    expect(updateLands({ sent: undefined, stored: 'b' })).toBe(true);
    expect(updateLands({ sent: '', stored: 'b' })).toBe(true);
    expect(updateLands({ sent: 'a', stored: 'a' })).toBe(true);
    expect(updateLands({ sent: 'a', stored: 'b' })).toBe(false);
    expect(updateLands({ sent: 'a', stored: undefined })).toBe(true);
    expect(updateLands({ sent: 'a', stored: '' })).toBe(true);
  });

  it('is refused when it names a field the host keeps as its own, the state id among them', () => {
    expect(refusedUpdateFields({ lf_state_id: 'x', access_token: 'y' })).toEqual(['lf_state_id']);
    expect(refusedUpdateFields({ LF_STATE_ID: 'x' })).toEqual(['LF_STATE_ID']);
    expect(refusedUpdateFields({ baseUrl: 'u', access_token: 'y' })).toEqual(['baseUrl']);
    expect(refusedUpdateFields({ access_token: 'y' })).toEqual([]);
  });
});

describe('what the definition says about its state', () => {
  it('names the package whose state a component keeps, and a component that keeps none names none', async () => {
    expect((await loadComponentModule(keeperWasm, { declared: DECLARED })).statePackage).toBe(MODULE);
    const stateless = await loadComponentModule(airtableWasm, { reaches: ['api.airtable.com'], declared: { package: '@lf/airtable', capabilities: [] } });
    expect(stateless.statePackage).toBeUndefined();
  });

  it("reads the manifest with a lending that refuses, so a manifest that touched state would be refused", async () => {
    const lendings: string[] = [];
    const original = stateHost.callScope;
    jest.spyOn(stateHost, 'callScope').mockImplementation(() => {
      const scope = original();
      return {
        imports: scope.imports,
        open: (lending) => {
          lendings.push(lending.state.kind === 'refused' ? lending.state.why : lending.state.kind);
          return scope.open(lending);
        },
      };
    });
    const definition = await loadComponentModule(keeperWasm, { declared: DECLARED, log: keptLog() });
    expect(definition.manifest.adapterType).toBe('keeper');
    expect(lendings).toEqual(['module state is not lent to a "manifest" call']);
  });
});
