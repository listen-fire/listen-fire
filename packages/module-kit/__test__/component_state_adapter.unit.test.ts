// A component that keeps state, loaded as an adapter module: each call of it
// is lent its credential's state by its method and where it is made, and the
// component never sees the state id. The kit keeper
// (__test__/fixtures/keeper) keeps a count of its reads and a note in the
// state it is lent.

import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

import { META_RECORD_TYPE, makeStablePosition } from 'engine-contracts';
import type { GetRelatedInput, PluginDeclaration, SourcePosition } from 'engine-contracts';

import { loadComponent, loadComponentModule, refusedUpdateFields, updateLands } from '../component_host';
import type { LoadedComponent } from '../component_host';
import * as stateHost from '../component_state_host';
import type { CredentialFields, ModuleCredential, ModuleLog } from '../define';
import { defineModule } from '../define';
import type { AdapterModuleDefinition, ModuleContext, ModuleCreation } from '../define';
import { refusingFiles, refusingKv } from '../in_process';
import { adapterInProcess, pluginsInProcess } from '../in_process_adapter';
import { limitedModuleState, memoryModuleState } from '../module_state';
import type { ModuleStateStore } from '../module_state';
import * as stateLending from '../state_lending';
import { inCallOrigin } from '../state_lending';
import type { Lending } from '../state_lending';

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
  /** Replaces the credential built from `fields` and `credentialName`. */
  credential?: ModuleCredential;
  moduleState?: ModuleStateStore | null;
  constructionArgs?: Record<string, string>;
}

async function adapterOver(setup: Setup = {}) {
  const log = keptLog();
  const options = { declared: DECLARED, log };
  const definition = await loadComponentModule(keeperWasm, options);
  const fields = setup.fields ?? new Map([['token', 't'], ['lf_state_id', 's1']]);
  const raw = setup.moduleState === null ? undefined : (setup.moduleState ?? memoryModuleState());
  // As a host lends it: wrapped with the limits.
  const lent = raw === undefined ? undefined : limitedModuleState(raw);
  const { adapter } = adapterInProcess(definition, {
    tenant: TENANT,
    credential: setup.credential ?? credentialOver(fields, setup.credentialName),
    log,
    files: refusingFiles('no files here'),
    kv: refusingKv('no kv here'),
    validateResults: true,
    ...(setup.constructionArgs !== undefined ? { constructionArgs: setup.constructionArgs } : {}),
    ...(lent !== undefined ? { moduleState: lent } : {}),
  });
  return { adapter, log, options, definition, raw, lent };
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
    // The address field is the one the package names, in any letter case; a field named baseUrl is no other's.
    expect(refusedUpdateFields({ BaseURL: 'u', access_token: 'y' }, 'baseUrl')).toEqual(['BaseURL']);
    expect(refusedUpdateFields({ baseUrl: 'u' })).toEqual([]);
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

const RUN = { kind: 'run', runId: 'r1' } as const;
const NO_ORIGIN = 'this host did not say where the "getRelated" call is made, so it lends no module state';

const answering = (body: object) => JSON.stringify({ ok: true, result: [], ...body });
const update = (fields: Record<string, string>) => ({ credentialUpdate: { name: 'c', fields } });

/** What each call to the component was lent, in order. */
function lentTo(call: jest.SpyInstance<Promise<string>, Parameters<LoadedComponent['call']>>) {
  return call.mock.calls.map(([, request]) => request.lending);
}

describe('a credential update answered by a call, through send', () => {
  function spiedCredential(fields: Map<string, string>, read?: () => Promise<CredentialFields>) {
    const credential: ModuleCredential = { ...credentialOver(fields), update: jest.fn(async () => undefined) };
    return read === undefined ? credential : { ...credential, fields: read };
  }

  it('is written when the state ids agree', async () => {
    const fields = new Map([['token', 't'], ['lf_state_id', 's1']]);
    const credential = spiedCredential(fields);
    const { adapter, options } = await adapterOver({ credential });
    jest.spyOn(await loadComponent(keeperWasm, options), 'call').mockResolvedValue(answering(update({ access_token: 'new' })));
    await inCallOrigin(RUN, () => adapter.getRelated(notes));
    expect(credential.update).toHaveBeenCalledTimes(1);
    expect(credential.update).toHaveBeenCalledWith({ access_token: 'new' });
  });

  it('is not written, and the warning is logged, when the credential was signed in again while the call ran', async () => {
    const fields = new Map([['token', 't'], ['lf_state_id', 's1']]);
    const credential = spiedCredential(fields);
    const { adapter, options, log } = await adapterOver({ credential });
    jest.spyOn(await loadComponent(keeperWasm, options), 'call').mockImplementation(async () => {
      fields.set('lf_state_id', 's2');
      return answering(update({ access_token: 'new' }));
    });
    const warn = jest.spyOn(log, 'warn');
    await inCallOrigin(RUN, () => adapter.getRelated(notes));
    expect(credential.update).not.toHaveBeenCalled();
    expect(warn).toHaveBeenCalledWith('credential "c" was signed in again while a call made with the earlier sign-in ran, so the credential update that call answered is not written');
  });

  it('is written when the second read of the credential fails, since a rotated token must not be lost', async () => {
    const fields = new Map([['token', 't'], ['lf_state_id', 's1']]);
    let reads = 0;
    const credential = spiedCredential(fields, async () => {
      if (++reads > 1) throw new Error('the credential store is down');
      return Object.fromEntries(fields);
    });
    const { adapter, options } = await adapterOver({ credential });
    jest.spyOn(await loadComponent(keeperWasm, options), 'call').mockResolvedValue(answering(update({ access_token: 'new' })));
    await inCallOrigin(RUN, () => adapter.getRelated(notes));
    expect(reads).toBe(2);
    expect(credential.update).toHaveBeenCalledWith({ access_token: 'new' });
  });
});

describe('the origin of a call is read where the adapter method starts', () => {
  const unauthorized = JSON.stringify({ ok: false, error: { code: 'unauthorized', message: 'expired', retryable: false } });

  function refreshing(): ModuleCredential {
    return { ...credentialOver(new Map([['token', 't'], ['lf_state_id', 's1']])), refresh: jest.fn(async () => ({ token: 't2' })) };
  }

  it('lends the retry after a credential refresh by the same origin as the first try', async () => {
    const credential = refreshing();
    const { adapter, options } = await adapterOver({ credential });
    const call = jest.spyOn(await loadComponent(keeperWasm, options), 'call').mockResolvedValueOnce(unauthorized).mockResolvedValueOnce(answering({}));
    await inCallOrigin(RUN, () => adapter.getRelated(notes));
    expect(credential.refresh).toHaveBeenCalledTimes(1);
    const [first, second] = lentTo(call);
    expect(first?.run).toBe('r1');
    expect(second?.run).toBe('r1');
    expect(second?.state.kind).toBe('readWrite');
  });

  // Read a second time, after the first try has waited, the origin could be lost to the shared loop the component resumes on.
  it('reads the origin once for a call, and once for a call retried after a refresh', async () => {
    const credential = refreshing();
    const { adapter, options } = await adapterOver({ credential });
    const origin = jest.spyOn(stateLending, 'currentCallOrigin');
    await inCallOrigin(RUN, () => adapter.getRelated(notes));
    expect(origin).toHaveBeenCalledTimes(1);
    origin.mockClear();
    const call = jest.spyOn(await loadComponent(keeperWasm, options), 'call').mockResolvedValueOnce(unauthorized).mockResolvedValueOnce(answering({}));
    await inCallOrigin(RUN, () => adapter.getRelated(notes));
    expect(call).toHaveBeenCalledTimes(2);
    expect(origin).toHaveBeenCalledTimes(1);
  });

  it('still refuses a call with no origin, naming its method, on the retry too', async () => {
    const credential = refreshing();
    const { adapter, options } = await adapterOver({ credential });
    const call = jest.spyOn(await loadComponent(keeperWasm, options), 'call').mockResolvedValue(unauthorized);
    await expect(adapter.getRelated(notes)).rejects.toThrow('expired');
    expect(lentTo(call).map((lending) => (lending?.state.kind === 'refused' ? lending.state.why : lending?.state.kind))).toEqual([NO_ORIGIN, NO_ORIGIN]);
  });
});

describe('the stream of pages says when the module cut its walk', () => {
  it('fails after the last item of a last page that says more, as a page does not hide it', async () => {
    const { adapter, options } = await adapterOver();
    jest.spyOn(await loadComponent(keeperWasm, options), 'call').mockResolvedValue(answering({ result: { items: [], more: true } }));
    const stream = adapter.iterateRelated?.(notes);
    if (stream === undefined) throw new Error('the keeper offers no pages');
    await expect(inCallOrigin(RUN, async () => {
      for await (const _ of stream);
    })).rejects.toThrow('cut');
    expect(await inCallOrigin(RUN, () => adapter.iterateRelatedPage?.(notes))).toEqual({ items: [], more: true });
  });
});

describe('a page asked for later is lent by where it is asked for', () => {
  // The pages of `iterateRelated` are asked for one `next()` at a time.
  async function iterating() {
    const { adapter, options } = await adapterOver();
    const call = jest.spyOn(await loadComponent(keeperWasm, options), 'call');
    const iterable = adapter.iterateRelated?.(notes);
    if (iterable === undefined) throw new Error('the keeper offers no pages');
    return { pages: iterable[Symbol.asyncIterator](), call };
  }

  const described = (lending: Lending | undefined) => (lending?.state.kind === 'refused' ? lending.state.why : `${lending?.state.kind} run=${lending?.run}`);

  it('began inside a run, a later page asked for outside any origin is refused as a call with no origin', async () => {
    const { pages, call } = await iterating();
    expect((await inCallOrigin(RUN, () => pages.next())).done).toBe(false);
    await expect(pages.next()).rejects.toThrow('this host did not say where the "iterateRelatedPage" call is made, so it lends no module state');
    expect(lentTo(call).map(described)).toEqual(['readWrite run=r1', 'this host did not say where the "iterateRelatedPage" call is made, so it lends no module state']);
  });

  it('began outside any origin, the first page is refused and the iteration is over, so a later page inside a run is never asked for', async () => {
    const { pages, call } = await iterating();
    await expect(pages.next()).rejects.toThrow('this host did not say where the "iterateRelatedPage" call is made, so it lends no module state');
    expect(await inCallOrigin(RUN, () => pages.next())).toEqual({ done: true, value: undefined });
    expect(call).toHaveBeenCalledTimes(1);
  });

  it('began inside a run, a later page asked for inside an arrival is refused state, never lent the run\'s', async () => {
    const { pages, call } = await iterating();
    await inCallOrigin(RUN, () => pages.next());
    await expect(inCallOrigin({ kind: 'arrival' }, () => pages.next())).rejects.toThrow('module state is not lent while an arrival is judged');
    expect(lentTo(call).map(described)).toEqual(['readWrite run=r1', 'module state is not lent while an arrival is judged']);
  });

  it('began inside one run, a later page asked for inside another is lent by the other', async () => {
    const { pages, call } = await iterating();
    await inCallOrigin(RUN, () => pages.next());
    await inCallOrigin({ kind: 'run', runId: 'r2' }, () => pages.next());
    expect(lentTo(call).map(described)).toEqual(['readWrite run=r1', 'readWrite run=r2']);
  });
});

describe('the state id a credential holds', () => {
  it('is no state id when it is not a text', async () => {
    const credential: ModuleCredential = { name: 'c', fields: async () => JSON.parse('{"token":"t","lf_state_id":5}'), update: async () => undefined };
    const { adapter } = await adapterOver({ credential });
    await expect(inCallOrigin(RUN, () => adapter.getRelated(notes))).rejects.toThrow('credential "c" has no state id, so it keeps no module state');
  });

  // Rust reads the exact name only (`state_id_of`, crates/lf/src/secrets.rs line 51), and so does Node.
  it('is read from the exact name lf_state_id only: LF_STATE_ID lends no state, and is not sent to the component', async () => {
    const { adapter, options } = await adapterOver({ fields: new Map([['token', 't'], ['LF_STATE_ID', 's1']]) });
    const call = jest.spyOn(await loadComponent(keeperWasm, options), 'call');
    await expect(inCallOrigin(RUN, () => adapter.getRelated(notes))).rejects.toThrow('credential "c" has no state id, so it keeps no module state');
    expect(call.mock.calls[0]?.[1].envelope.credential).toEqual({ name: 'c', fields: { token: 't' } });
  });
});

describe('the store is handed only to a definition that keeps state', () => {
  async function created(statePackage: string | undefined) {
    const { definition, lent } = await adapterOver();
    const create = jest.fn(definition.create);
    const shown: AdapterModuleDefinition = { ...definition, create };
    if (statePackage === undefined) Reflect.deleteProperty(shown, 'statePackage');
    adapterInProcess(shown, {
      tenant: TENANT,
      credential: credentialOver(new Map()),
      log: keptLog(),
      files: refusingFiles('no files here'),
      kv: refusingKv('no kv here'),
      validateResults: true,
      ...(lent !== undefined ? { moduleState: lent } : {}),
    });
    return { creation: create.mock.calls[0]?.[1], lent };
  }

  it('a definition with a package is handed it', async () => {
    const { creation, lent } = await created(MODULE);
    expect(creation).toEqual({ moduleState: lent });
  });

  it('a definition without one is handed none', async () => {
    expect((await created(undefined)).creation).toEqual({});
  });

  describe('on the plugin path', () => {
    const SEEN: PluginDeclaration = {
      priced: false,
      signature: { name: 'seen', description: 'Nothing.', params: [], dataDependency: 'none', additions: {}, effects: {}, output: { kind: 'value', type: { kind: 'string' }, description: 'Nothing.' } },
    };

    function plugin() {
      const create = jest.fn((_ctx: ModuleContext, _creation?: ModuleCreation) => ({ invokePlugin: async () => ({ text: 'done' }) }));
      return { create, definition: defineModule({ kind: 'plugin', name: '@acme/seen', credentials: [], plugins: [SEEN], create }) };
    }

    const hosted = () => ({
      tenant: TENANT,
      credential: credentialOver(new Map()),
      log: keptLog(),
      files: refusingFiles('no files here'),
      kv: refusingKv('no kv here'),
      validateResults: true,
      moduleState: limitedModuleState(memoryModuleState()),
    });

    it('a plugin definition that names no package is handed none, though its host has a store', () => {
      const { create, definition } = plugin();
      pluginsInProcess(definition, hosted());
      expect(create.mock.calls[0]?.[1]).toEqual({});
    });

    it('a plugin definition that names a package is handed the store, as an adapter is', () => {
      const { create, definition } = plugin();
      pluginsInProcess(Object.assign(definition, { statePackage: MODULE }), hosted());
      expect(create.mock.calls[0]?.[1]).toEqual({ moduleState: expect.anything() });
    });
  });
});
