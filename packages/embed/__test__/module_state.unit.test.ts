// Module state through the embedded host: the host makes each connection's
// state id (never the caller), lends a run's calls the state of the
// credential they carry, judges an arrival and builds a catalog in their own
// origins, keeps every store call under the tenant it was made for, and
// deletes a credential's state when the credential ends: a disconnect, a new
// OAuth sign in. The kit keeper (packages/module-kit/__test__/fixtures/keeper)
// counts its reads in its state and answers the count as a note.

import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { promisify } from 'node:util';

import { BASE_RUNTIME_CAPABILITIES, type Arrival } from 'engine-contracts';
import { loadComponentModule } from 'module-kit/component_host';
import {
  currentCallOrigin,
  defineModule,
  limitedModuleState,
  memoryModuleState,
  type AdapterModuleDefinition,
  type AdapterModuleMethods,
  type CallOrigin,
  type ModuleContext,
  type ModuleLog,
  type ModuleStateStore,
} from 'module-kit';
import type { Adapter } from 'movement-engine/public/adapter';
import { createMemoryVault, type MemoryVault } from 'movement-engine/public/secrets';

import { createEmbeddedHost, loadInstalledModules, memoryEmbeddedHostStore, type EmbeddedHost, type EmbeddedHostStore } from '..';

const REPO = resolve(__dirname, '../../..');
const KEEPER_WASM = join(REPO, 'packages/module-kit/__test__/fixtures/keeper/keeper.wasm');
const AIRTABLE_WASM = join(REPO, 'modules/airtable/dist/airtable.wasm');
const KEEPER = '@lf/keeper';
const AWAITER = '@lf/awaiter';

jest.setTimeout(120_000);

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

let keeper: AdapterModuleDefinition;
let airtable: AdapterModuleDefinition;
let awaiter: AdapterModuleDefinition;
/** What the awaiter's component says, as its loader hears it. */
const awaiterSaid: string[] = [];
/** What the keeper's component says, as its loader hears it. */
const keeperSaid: string[] = [];

beforeAll(async () => {
  keeper = await loadComponentModule(KEEPER_WASM, { declared: { package: KEEPER, capabilities: ['state'] }, log: { ...SILENT, info: (message) => keeperSaid.push(message) } });
  airtable = await loadComponentModule(AIRTABLE_WASM, { reaches: ['api.airtable.com'] });
  // Built in a child process: the build is an ES module, which jest does not load.
  const { stdout } = await promisify(execFile)(process.execPath, [join(__dirname, 'fixtures/awaiter/build.mjs')]);
  awaiter = await loadComponentModule(stdout.trim(), { declared: { package: AWAITER, capabilities: ['state'] }, log: { ...SILENT, info: (message) => awaiterSaid.push(message) } });
});

/** The keeper with an OAuth 2 credential: each connect is a new sign in. */
function oauthKeeper(): AdapterModuleDefinition {
  return {
    ...keeper,
    credentials: [
      {
        name: 'token',
        kind: 'oauth2',
        fields: [],
        oauth2: { authorizeUrl: 'https://keeper.example/authorize', tokenUrl: 'https://keeper.example/token', scopes: [], clientAuth: 'body' },
      },
    ],
  };
}

/** A store over `inner` whose deletes throw while `failing` says so. */
function failingDeletes(inner: ModuleStateStore): { store: ModuleStateStore; failing: { on: boolean }; deletes: () => number } {
  const failing = { on: false };
  let deletes = 0;
  const deleting = async <T>(work: () => Promise<T>): Promise<T> => {
    deletes += 1;
    if (failing.on) throw new Error('the store is down');
    return work();
  };
  return {
    failing,
    deletes: () => deletes,
    store: {
      get: (at, key) => inner.get(at, key),
      entries: (at, prefix, after) => inner.entries(at, prefix, after),
      write: (at, change) => inner.write(at, change),
      deleteState: (of) => deleting(() => inner.deleteState(of)),
      deleteModule: (of) => deleting(() => inner.deleteModule(of)),
    },
  };
}

/** What a connect says when the delete of an old id's state fails, and what a disconnect says. */
function connectLeft(options: { name: string; id: string }): string {
  return `deleting the module state under state id "${options.id}" failed: connection "${options.name}" stands, and the old values were not deleted`;
}

function disconnectLeft(options: { name: string; id: string }): string {
  return `deleting the module state under state id "${options.id}" failed: connection "${options.name}" stays, and its values were not deleted`;
}

/** One connection of a tenant, on a host. */
interface Ref {
  k: Keeping;
  tenant: string;
  name: string;
}

interface Keeping {
  host: EmbeddedHost;
  store: EmbeddedHostStore;
  vault: MemoryVault;
  raw: ModuleStateStore;
}

function packageOf(module: AdapterModuleDefinition): string {
  if (module === airtable) return '@lf/airtable';
  return module === awaiter ? AWAITER : KEEPER;
}

/** A store object of its own over `raw`, as a host in another process has. */
function processOf(raw: ModuleStateStore): ModuleStateStore {
  return {
    get: (at, key) => raw.get(at, key),
    entries: (at, prefix, after) => raw.entries(at, prefix, after),
    write: (at, change) => raw.write(at, change),
    deleteState: (of) => raw.deleteState(of),
    deleteModule: (of) => raw.deleteModule(of),
  };
}

function keeping(options: { modules?: readonly AdapterModuleDefinition[]; moduleState?: ModuleStateStore; raw?: ModuleStateStore; vault?: MemoryVault; store?: EmbeddedHostStore; log?: Pick<ModuleLog, 'warn'>; builds?: { count: number } } = {}): Keeping {
  const raw = options.raw ?? memoryModuleState();
  const store = options.store ?? memoryEmbeddedHostStore();
  const vault = options.vault ?? createMemoryVault();
  const host = createEmbeddedHost({
    modules: (options.modules ?? [keeper]).map((module) => ({ module, package: packageOf(module) })),
    store,
    secrets: vault,
    moduleState: options.moduleState ?? processOf(raw),
    moduleHost: () => {
      if (options.builds !== undefined) options.builds.count += 1;
      return { log: SILENT };
    },
    ...(options.log !== undefined ? { log: options.log } : {}),
  });
  return { host, store, vault, raw };
}

/** A program that reads the keeper's Notes through credential `name`. The
 *  keeper pages them in two, each page a read it counts in its state. */
function lookProgram(name: string): string {
  return `import { \`${KEEPER}\` as keeper } from adapters
import { ${name} } from credentials

far = connect keeper using ${name}

function look_${name}(run: <manual-[:Invocations]->>) {
  listed = far-[r:Notes]-> {
    return r.Text
  }
  return listed
}

listen to manual-[:Invocations]-> fire look_${name}
`;
}

async function saveLook({ k, tenant, name }: Ref): Promise<void> {
  const saved = await k.host.save(tenant, { name: `look_${name}`, source: lookProgram(name) });
  expect(saved.saved ? [] : saved.problems).toEqual([]);
}

/** One run of the look program, and the reads its connection's state has
 *  counted after it: two a run, one for each page. A page refused state
 *  would fail the run. */
async function reads({ k, tenant, name }: Ref): Promise<string> {
  const [ran, ...more] = await k.host.run(tenant, { program: `look_${name}` });
  expect(more).toEqual([]);
  if (ran?.outcome.ok !== true) throw new Error(`the run failed: ${JSON.stringify(ran?.outcome)}`);
  return `reads=${(await k.raw.get({ tenant, stateId: await stateIdOf({ k, tenant, name }), module: KEEPER }, 'reads')) ?? 'none'}`;
}

async function refOf({ k, tenant, name }: Ref): Promise<string> {
  const ref = (await k.store.connections.list(tenant)).find((connection) => connection.name === name)?.credentialRef;
  if (ref === undefined) throw new Error(`${tenant} has no connection ${name} with a credential`);
  return ref;
}

async function storedFields({ k, tenant, name }: Ref): Promise<Record<string, string>> {
  return (await k.vault.resolve(await refOf({ k, tenant, name })))?.fields ?? {};
}

async function stateIdOf({ k, tenant, name }: Ref): Promise<string> {
  const id = (await storedFields({ k, tenant, name })).lf_state_id;
  if (id === undefined) throw new Error(`${tenant}'s ${name} has no state id`);
  return id;
}

async function keysOf(raw: ModuleStateStore, at: { tenant: string; stateId: string }): Promise<string[]> {
  return (await raw.entries({ ...at, module: KEEPER }, '', undefined)).entries.map((entry) => entry.key);
}

/** The keeper under another adapter type and state package (and, if asked, an OAuth 2 credential): a second module over the same component. */
function keeperAs(options: { adapterType: string; oauth?: boolean }): AdapterModuleDefinition {
  const base = options.oauth === true ? oauthKeeper() : keeper;
  return { ...base, manifest: { ...base.manifest, adapterType: options.adapterType }, statePackage: options.adapterType };
}

async function keysIn(raw: ModuleStateStore, at: { tenant: string; stateId: string; module: string }): Promise<string[]> {
  return (await raw.entries(at, '', undefined)).entries.map((entry) => entry.key);
}

describe('module state through the embedded host', () => {
  it("a connection's state outlives its runs, each page of a listing is lent the run's state, and a second connection keeps its own", async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await k.host.connect('acme', { name: 'k2', module: keeper, credential: { token: 'two' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    await saveLook({ k, tenant: 'acme', name: 'k2' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=4');
    expect(await reads({ k, tenant: 'acme', name: 'k2' })).toBe('reads=2');
  });

  it('the host makes the state id, a lower case UUID, for every connect with a credential, whether or not the module keeps state today', async () => {
    const k = keeping({ modules: [keeper, airtable] });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await k.host.connect('acme', { name: 'crm', module: airtable, credential: { access_token: 'fake' } });
    expect(await stateIdOf({ k, tenant: 'acme', name: 'k1' })).toMatch(/^[0-9a-f-]{36}$/);
    expect(await stateIdOf({ k, tenant: 'acme', name: 'crm' })).toMatch(/^[0-9a-f-]{36}$/);
    expect((await storedFields({ k, tenant: 'acme', name: 'crm' })).access_token).toBe('fake');
  });

  it('a disconnect of a module that keeps no state asks no delete; a later connect deletes the id it leaves behind, under every module', async () => {
    const raw = memoryModuleState();
    const deleting = failingDeletes(raw);
    const k = keeping({ modules: [airtable], raw, moduleState: deleting.store });
    await k.host.connect('acme', { name: 'crm', module: airtable, credential: { access_token: 'one' } });
    await k.host.disconnect('acme', 'crm');
    expect(deleting.deletes()).toBe(0);
    await k.host.connect('acme', { name: 'crm', module: airtable, credential: { access_token: 'two' } });
    expect(deleting.deletes()).toBe(1);
    await k.host.disconnect('acme', 'crm');
    expect(deleting.deletes()).toBe(1);
  });

  it('a connection made while its module kept no state is lent state under the same id once the module does, with no new connect', async () => {
    const store = memoryEmbeddedHostStore();
    const vault = createMemoryVault();
    const raw = memoryModuleState();
    const stateless: AdapterModuleDefinition = { ...keeper, statePackage: undefined };
    const before = keeping({ modules: [stateless], store, vault, raw });
    await before.host.connect('acme', { name: 'k1', module: stateless, credential: { token: 'one' } });
    const id = await stateIdOf({ k: before, tenant: 'acme', name: 'k1' });
    expect(id).toMatch(/^[0-9a-f-]{36}$/);
    const after = keeping({ modules: [keeper], store, vault, raw });
    await saveLook({ k: after, tenant: 'acme', name: 'k1' });
    expect(await reads({ k: after, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(await stateIdOf({ k: after, tenant: 'acme', name: 'k1' })).toBe(id);
  });

  it.each(['lf_state_id', 'LF_STATE_ID', 'Lf_State_Id'])('a credential naming %s is refused before anything is stored', async (field) => {
    const k = keeping({ modules: [keeper, airtable] });
    for (const module of [keeper, airtable]) {
      await expect(k.host.connect('acme', { name: 'k1', module, credential: { token: 'one', [field]: 'chosen' } })).rejects.toThrow(
        'the credential for connection "k1" names lf_state_id, which this host makes itself',
      );
    }
    expect(await k.store.connections.list('acme')).toEqual([]);
    expect(await k.vault.resolve('acme/k1')).toBeNull();
  });

  it('a caller cannot point its connection at another connection\'s state by connecting again with its id', async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await k.host.connect('acme', { name: 'k2', module: keeper, credential: { token: 'two' } });
    const k1 = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    await expect(k.host.connect('acme', { name: 'k2', module: keeper, credential: { token: 'two', lf_state_id: k1 } })).rejects.toThrow('names lf_state_id');
    expect(await stateIdOf({ k, tenant: 'acme', name: 'k2' })).not.toBe(k1);
  });

  it('a static credential connected again (a rotated key) keeps its state id and its state; nothing is deleted', async () => {
    const raw = memoryModuleState();
    const deleting = failingDeletes(raw);
    const k = keeping({ raw, moduleState: deleting.store });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=4');
    const id = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    // A store whose delete throws shows no delete is asked for.
    deleting.failing.on = true;
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'rotated' } });
    expect(await storedFields({ k, tenant: 'acme', name: 'k1' })).toEqual({ token: 'rotated', lf_state_id: id });
    expect(deleting.deletes()).toBe(0);
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=6');
  });

  it('a static credential stored with an empty state id is given a new one', async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    k.vault.put(await refOf({ k, tenant: 'acme', name: 'k1' }), { token: 'one', lf_state_id: '' });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    expect(await stateIdOf({ k, tenant: 'acme', name: 'k1' })).toMatch(/^[0-9a-f-]{36}$/);
  });

  it('a static connect after a disconnect makes a new id, and never sees the old values, not even ones written after the delete', async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    await k.host.disconnect('acme', 'k1');
    // A run in flight at the disconnect can still write once the delete is done.
    await limitedModuleState(k.raw).set({ tenant: 'acme', stateId: old, module: KEEPER }, 'reads', '40');
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'another account' } });
    const now = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    expect(now).not.toBe(old);
    expect(now).toMatch(/^[0-9a-f-]{36}$/);
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual([]);
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
  });

  it('a static connect over a vault record whose connection was replaced (connected again without a credential) makes a new id and deletes the old id\'s state', async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    const ref = await refOf({ k, tenant: 'acme', name: 'k1' });
    await k.host.connect('acme', { name: 'k1', module: keeper });
    expect((await k.vault.resolve(ref))?.fields.lf_state_id).toBe(old);
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'two' } });
    const now = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    expect(now).not.toBe(old);
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual([]);
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
  });

  it("a static connect whose old id's state cannot be deleted rejects with the old id named; the new connection stands and starts afresh", async () => {
    const raw = memoryModuleState();
    const deleting = failingDeletes(raw);
    const k = keeping({ raw, moduleState: deleting.store });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    await k.host.disconnect('acme', 'k1');
    await limitedModuleState(raw).set({ tenant: 'acme', stateId: old, module: KEEPER }, 'reads', '40');
    deleting.failing.on = true;
    const failure = await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'two' } }).then(
      () => undefined,
      (error: unknown) => error,
    );
    expect(failure).toEqual(new Error(connectLeft({ name: 'k1', id: old })));
    expect(failure instanceof Error ? failure.cause : undefined).toEqual(new Error('the store is down'));
    expect(await stateIdOf({ k, tenant: 'acme', name: 'k1' })).not.toBe(old);
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual(['reads']);
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
  });

  it("a connection replaced by another module's, then by the first module's with another key, never sees the first values, and none are left in the store", async () => {
    const other = keeperAs({ adapterType: '@lf/keeper-b' });
    const k = keeping({ modules: [keeper, other] });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    const first = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    await limitedModuleState(k.raw).set({ tenant: 'acme', stateId: first, module: KEEPER }, 'reads', '40');
    await limitedModuleState(k.raw).set({ tenant: 'acme', stateId: first, module: '@lf/keeper-b' }, 'seen', '"b"');
    await k.host.connect('acme', { name: 'k1', module: other, credential: { token: 'two' } });
    const second = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    expect(second).not.toBe(first);
    expect(await keysIn(k.raw, { tenant: 'acme', stateId: first, module: KEEPER })).toEqual([]);
    expect(await keysIn(k.raw, { tenant: 'acme', stateId: first, module: '@lf/keeper-b' })).toEqual([]);
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'another account' } });
    const third = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    expect([first, second]).not.toContain(third);
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
  });

  it('an OAuth connection replaced by a static one of another module gets a new id, and the OAuth module\'s state under the old id is deleted', async () => {
    const oauth = keeperAs({ adapterType: '@lf/keeper-oauth', oauth: true });
    const k = keeping({ modules: [keeper, oauth] });
    await k.host.connect('acme', { name: 'k1', module: oauth, credential: { access_token: 'first' } });
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    await limitedModuleState(k.raw).set({ tenant: 'acme', stateId: old, module: '@lf/keeper-oauth' }, 'reads', '40');
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    expect(await stateIdOf({ k, tenant: 'acme', name: 'k1' })).not.toBe(old);
    expect(await keysIn(k.raw, { tenant: 'acme', stateId: old, module: '@lf/keeper-oauth' })).toEqual([]);
  });

  it("a connect that replaces a state id another connection holds (a vault seeded by hand) deletes nothing, and the other connection keeps its values", async () => {
    const raw = memoryModuleState();
    const deleting = failingDeletes(raw);
    const k = keeping({ raw, moduleState: deleting.store });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await k.host.connect('acme', { name: 'k2', module: keeper, credential: { token: 'two' } });
    const shared = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    k.vault.put(await refOf({ k, tenant: 'acme', name: 'k2' }), { token: 'two', lf_state_id: shared });
    await saveLook({ k, tenant: 'acme', name: 'k2' });
    expect(await reads({ k, tenant: 'acme', name: 'k2' })).toBe('reads=2');
    await k.host.connect('acme', { name: 'k1', module: keeper });
    // A delete would throw: none may be asked for.
    deleting.failing.on = true;
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'three' } });
    expect(deleting.deletes()).toBe(0);
    expect(await stateIdOf({ k, tenant: 'acme', name: 'k1' })).not.toBe(shared);
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: shared })).toEqual(['reads']);
    expect(await reads({ k, tenant: 'acme', name: 'k2' })).toBe('reads=4');
  });

  it('a connect again after one whose delete rejected asks for no delete and does not throw', async () => {
    const raw = memoryModuleState();
    const deleting = failingDeletes(raw);
    const k = keeping({ raw, moduleState: deleting.store });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    await k.host.disconnect('acme', 'k1');
    await limitedModuleState(raw).set({ tenant: 'acme', stateId: old, module: KEEPER }, 'reads', '40');
    deleting.failing.on = true;
    await expect(k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'two' } })).rejects.toThrow(connectLeft({ name: 'k1', id: old }));
    const asked = deleting.deletes();
    const now = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'two' } });
    expect(deleting.deletes()).toBe(asked);
    expect(await stateIdOf({ k, tenant: 'acme', name: 'k1' })).toBe(now);
  });

  it("disconnect deletes the connection's state; connecting again starts afresh", async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=4');
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual(['reads']);
    await k.host.disconnect('acme', 'k1');
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual([]);
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
  });

  it('a disconnect whose delete throws rejects, and leaves the connection and its state', async () => {
    const raw = memoryModuleState();
    const deleting = failingDeletes(raw);
    const k = keeping({ raw, moduleState: deleting.store });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const id = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    deleting.failing.on = true;
    await expect(k.host.disconnect('acme', 'k1')).rejects.toThrow(disconnectLeft({ name: 'k1', id }));
    expect((await k.store.connections.list('acme')).map((connection) => connection.name)).toEqual(['k1']);
    expect(await stateIdOf({ k, tenant: 'acme', name: 'k1' })).toBe(id);
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=4');
    deleting.failing.on = false;
    await k.host.disconnect('acme', 'k1');
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: id })).toEqual([]);
  });

  it("an OAuth credential connected again is a new sign in: a new id, and the old id's state deleted", async () => {
    const oauth = oauthKeeper();
    const k = keeping({ modules: [oauth] });
    await k.host.connect('acme', { name: 'k1', module: oauth, credential: { access_token: 'first' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=4');
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    await k.host.connect('acme', { name: 'k1', module: oauth, credential: { access_token: 'second' } });
    const now = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    expect(now).not.toBe(old);
    expect(now).toMatch(/^[0-9a-f-]{36}$/);
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual([]);
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: now })).toEqual(['reads']);
  });

  it("an OAuth connect whose delete throws rejects; the new sign in is stored, and never lent the old sign in's values", async () => {
    const oauth = oauthKeeper();
    const raw = memoryModuleState();
    const deleting = failingDeletes(raw);
    const k = keeping({ modules: [oauth], raw, moduleState: deleting.store });
    await k.host.connect('acme', { name: 'k1', module: oauth, credential: { access_token: 'first' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    deleting.failing.on = true;
    await expect(k.host.connect('acme', { name: 'k1', module: oauth, credential: { access_token: 'second' } })).rejects.toThrow(connectLeft({ name: 'k1', id: old }));
    const now = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    expect(now).not.toBe(old);
    expect((await storedFields({ k, tenant: 'acme', name: 'k1' })).access_token).toBe('second');
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    // The old state is left under an id no connection reaches.
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual(['reads']);
  });

  it('two connections holding one id (a vault seeded by hand): a disconnect keeps the state while the other holds it, and the last deletes it', async () => {
    const raw = memoryModuleState();
    const deleting = failingDeletes(raw);
    const k = keeping({ raw, moduleState: deleting.store });
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await k.host.connect('acme', { name: 'k2', module: keeper, credential: { token: 'two' } });
    const shared = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    k.vault.put(await refOf({ k, tenant: 'acme', name: 'k2' }), { token: 'two', lf_state_id: shared });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    // Held elsewhere, so no delete is asked for: a store whose delete throws does not stop it.
    deleting.failing.on = true;
    await k.host.disconnect('acme', 'k2');
    expect(deleting.deletes()).toBe(0);
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: shared })).toEqual(['reads']);
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=4');
    // The last holder: its delete throws, and it stays.
    await expect(k.host.disconnect('acme', 'k1')).rejects.toThrow(disconnectLeft({ name: 'k1', id: shared }));
    expect((await k.store.connections.list('acme')).map((connection) => connection.name)).toEqual(['k1']);
    deleting.failing.on = false;
    await k.host.disconnect('acme', 'k1');
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: shared })).toEqual([]);
  });

  it('two hosts of different tenants over one store, their vaults seeded with one id, never see each other\'s state', async () => {
    const raw = memoryModuleState();
    const acme = keeping({ raw });
    const globex = keeping({ raw });
    await acme.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await globex.host.connect('globex', { name: 'k1', module: keeper, credential: { token: 'one' } });
    const id = await stateIdOf({ k: acme, tenant: 'acme', name: 'k1' });
    globex.vault.put(await refOf({ k: globex, tenant: 'globex', name: 'k1' }), { token: 'one', lf_state_id: id });
    await saveLook({ k: acme, tenant: 'acme', name: 'k1' });
    await saveLook({ k: globex, tenant: 'globex', name: 'k1' });
    expect(await reads({ k: acme, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(await reads({ k: acme, tenant: 'acme', name: 'k1' })).toBe('reads=4');
    expect(await reads({ k: globex, tenant: 'globex', name: 'k1' })).toBe('reads=2');
    await globex.host.disconnect('globex', 'k1');
    expect(await keysOf(raw, { tenant: 'globex', stateId: id })).toEqual([]);
    expect(await keysOf(raw, { tenant: 'acme', stateId: id })).toEqual(['reads']);
    expect(await reads({ k: acme, tenant: 'acme', name: 'k1' })).toBe('reads=6');
  });

  it("the catalog is built in the command origin: a keeper's read is lent, its write refused as read only", async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    keeperSaid.splice(0);
    await k.host.catalog('acme');
    expect(keeperSaid).toContain('keeper listEntryPoints read=undefined write=module state is read only in a "listEntryPoints" call');
  });

  it("a delivery to a keeper listen runs its function as a run, lent the connection's state", async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    const source = `import { \`${KEEPER}\` as keeper } from adapters
import { k1 } from credentials

far = connect keeper using k1

function heard(n: <far-[:Notes]->>) {
  write far-[:Notes]-> { Text: "seen:\${n.Text}" }
}

listen to far-[:Notes]-> fire heard
`;
    const saved = await k.host.save('acme', { name: 'heard', source });
    expect(saved.saved ? [] : saved.problems).toEqual([]);
    const arrival: Arrival = { edge: 'Notes', identity: 'a1', landing: { recordId: 'a1', recordType: 'Note', fields: { text: 'arrived' } } };
    const [ran, ...more] = (await k.host.dispatch('acme', { adapterType: 'keeper', connection: 'k1', arrivals: [arrival] })).runs;
    expect(more).toEqual([]);
    expect(ran?.outcome).toMatchObject({ ok: true });
    expect(await k.raw.get({ tenant: 'acme', stateId: await stateIdOf({ k, tenant: 'acme', name: 'k1' }), module: KEEPER }, 'seen')).toBe('"arrived"');
  });
});

/** A notes module that keeps state (its definition names the package whose
 *  state it keeps) and records where each of its calls is made, and the
 *  context and creation it was made with. */
function recorder(seen: Array<{ method: string; origin: CallOrigin | undefined }>, made: Array<{ ctx: ModuleContext; creation: unknown }>): AdapterModuleDefinition {
  const noted = (method: string): void => {
    seen.push({ method, origin: currentCallOrigin() });
  };
  const create = (ctx: ModuleContext, creation?: unknown): AdapterModuleMethods => {
    made.push({ ctx, creation });
    const adapter: Adapter = {
      adapterType: 'notes',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => {
        noted('listEntryPoints');
        return [
          { typeId: 'Note', displayName: 'Note', readable: true, writable: true, listenable: true, delivery: 'connection' },
          { typeId: 'Comment', displayName: 'Comment', readable: false, writable: false },
        ];
      },
      describe: async (typeId) => {
        noted('describe');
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
      getFieldValue: async ({ position, fieldId }) => {
        const data = position.identity.kind === 'stable' ? position.identity.data : undefined;
        return data !== null && typeof data === 'object' ? (Reflect.get(data, fieldId) ?? null) : null;
      },
      getRelated: async () => {
        noted('getRelated');
        return [];
      },
      createRecord: async ({ recordType, fields }) => {
        noted('createRecord');
        return { adapterType: 'notes', externalId: 'made', recordType, data: { ...fields } };
      },
      updateRecord: async () => {
        throw new Error('not used');
      },
      deleteRecord: async () => {
        throw new Error('not used');
      },
      arrivals: {
        awaitKeys: async ({ heads }) => {
          noted('awaitKeys');
          return heads.map((head) => ({ key: `note:${head.recordId}` }));
        },
      },
    };
    return adapter;
  };
  const definition = defineModule({
    kind: 'adapter',
    name: '@test/notes',
    manifest: {
      adapterType: 'notes',
      displayName: 'Notes',
      description: 'A notes service.',
      supportedTriggers: ['webhook'],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord', 'updateRecord', 'awaitKeys'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
  return { ...definition, statePackage: '@test/notes' };
}

describe('where each call into a module is made', () => {
  const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function reply(note: <book-[:Note]->>) {
  listed = book-[n:Note]-> {
    return n.Title
  }
  said = await note-[:Comments]->
  write book-[:Note]-> { Title: "Re \${said.Body}" }
}

listen to book-[:Note]-> fire reply
`;

  it('a catalog is built in the command origin, a delivery judged in the arrival origin, and every call of a run in that run', async () => {
    const seen: Array<{ method: string; origin: CallOrigin | undefined }> = [];
    const notes = recorder(seen, []);
    const host = createEmbeddedHost({ modules: [notes], moduleHost: () => ({ log: SILENT }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'b' } });
    const saved = await host.save('acme', { name: 'reply', source });
    expect(saved.saved ? [] : saved.problems).toEqual([]);
    const building = seen.splice(0);
    expect(building.length).toBeGreaterThan(0);
    expect(building.every(({ origin }) => origin?.kind === 'command')).toBe(true);

    const arrived: Arrival = { edge: 'Note', identity: 'n1', version: 'one', landing: { recordId: 'n1', recordType: 'Note', fields: { Title: 'one' } } };
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [arrived] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true, parked: true });
    const delivered = seen.splice(0);
    // The delivery keys its run's waits first; the run then asks again as it awaits.
    const [judged, ...inRun] = delivered;
    expect(judged).toEqual({ method: 'awaitKeys', origin: { kind: 'arrival' } });
    expect(inRun.map(({ method }) => method)).toContain('getRelated');
    expect(inRun.map(({ origin }) => origin)).toEqual(inRun.map(() => ({ kind: 'run', runId: fired?.runId })));

    const comment: Arrival = { edge: 'Comments', identity: 'c1', key: 'note:n1', landing: { recordId: 'c1', recordType: 'Comment', fields: { Id: 'c1', Body: 'lunch?' } } };
    const [stepped] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [comment] })).runs;
    expect(stepped).toMatchObject({ runId: fired?.runId, outcome: { ok: true, parked: false } });
    const woken = seen.splice(0);
    expect(woken.map(({ method }) => method)).toContain('createRecord');
    expect(woken.map(({ origin }) => origin)).toEqual(woken.map(() => ({ kind: 'run', runId: fired?.runId })));
  });

  /** Where a write through what a definition was handed lands: the store it wraps. */
  async function landsIn(creation: unknown, stores: Record<string, ModuleStateStore>): Promise<string[]> {
    const lent = Reflect.get(Object(creation), 'moduleState');
    const at = { tenant: 'acme', stateId: 'probe', module: '@lf/notes' };
    await Reflect.apply(Reflect.get(Object(lent), 'set'), lent, [at, 'landed', '1']);
    const found: string[] = [];
    for (const [name, store] of Object.entries(stores)) if ((await store.get(at, 'landed')) === '1') found.push(name);
    return found;
  }

  it("the store goes to a module that keeps state only beside its context, never inside it, and a module host's own fields cannot replace it", async () => {
    const made: Array<{ ctx: ModuleContext; creation: unknown }> = [];
    const notes = recorder([], made);
    const given = memoryModuleState();
    const host = createEmbeddedHost({ modules: [notes], moduleState: given, moduleHost: () => ({ log: SILENT }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'b' } });
    await host.catalog('acme');
    expect(made).toHaveLength(1);
    // Wrapped with the limits, so the definition is handed the calls a module makes, never the raw store.
    expect(Object.keys(Object(made[0]?.creation))).toEqual(['moduleState']);
    expect(Reflect.get(Object(made[0]?.creation), 'moduleState')).not.toBe(given);
    expect(await landsIn(made[0]?.creation, { given })).toEqual(['given']);
    expect(reaches({ value: made[0]?.ctx, target: given, visited: new Set() })).toBe(false);
  });

  it("a module host that returns a moduleState of its own does not replace the host's store", async () => {
    const made: Array<{ ctx: ModuleContext; creation: unknown }> = [];
    const notes = recorder([], made);
    const given = memoryModuleState();
    const smuggled = memoryModuleState();
    // Not a fresh literal, so the type does not stop it: a host written in JavaScript could return it.
    const returned = { log: SILENT, moduleState: smuggled };
    const host = createEmbeddedHost({ modules: [notes], moduleState: given, moduleHost: () => returned });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'b' } });
    await host.catalog('acme');
    expect(made).toHaveLength(1);
    expect(await landsIn(made[0]?.creation, { given, smuggled })).toEqual(['given']);
    expect(reaches({ value: made[0]?.ctx, target: smuggled, visited: new Set() })).toBe(false);
  });

  it('a rotated static key reaches the module on its next load', async () => {
    const made: Array<{ ctx: ModuleContext; creation: unknown }> = [];
    const notes = recorder([], made);
    const host = createEmbeddedHost({ modules: [notes], moduleHost: () => ({ log: SILENT }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'first' } });
    await host.catalog('acme');
    expect((await made[0]?.ctx.credential.fields())?.book).toBe('first');
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'rotated' } });
    await host.catalog('acme');
    expect(made).toHaveLength(2);
    expect((await made[1]?.ctx.credential.fields())?.book).toBe('rotated');
  });

  it('a delivery refuses the state a module asks for in its awaitKeys, with the text for that row', async () => {
    const k = keeping({ modules: [awaiter] });
    await k.host.connect('acme', { name: 'north', module: awaiter, credential: { book: 'b' } });
    const source = `import { \`${AWAITER}\` as notes } from adapters
import { north } from credentials

book = connect notes using north

function reply(note: <book-[:Note]->>) {
  said = await note-[:Comments]->
  write book-[:Note]-> { Title: "Re \${said.Body}" }
}

listen to book-[:Note]-> fire reply
`;
    const saved = await k.host.save('acme', { name: 'reply', source });
    expect(saved.saved ? [] : saved.problems).toEqual([]);
    awaiterSaid.splice(0);
    const arrived: Arrival = { edge: 'Note', identity: 'n1', version: 'one', landing: { recordId: 'n1', recordType: 'Note', fields: { Title: 'one' } } };
    const [fired] = (await k.host.dispatch('acme', { adapterType: 'awaiter', arrivals: [arrived] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true, parked: true });
    expect(awaiterSaid).toContain('awaiter awaitKeys state=module state is not lent to a "awaitKeys" call');
  });
});

/** Whether `value` holds `target` at any depth of its own fields. */
function reaches({ value, target, visited }: { value: unknown; target: unknown; visited: Set<unknown> }): boolean {
  if (value === target) return true;
  if (value === null || (typeof value !== 'object' && typeof value !== 'function') || visited.has(value)) return false;
  visited.add(value);
  return Reflect.ownKeys(value).some((key) => {
    const descriptor = Reflect.getOwnPropertyDescriptor(value, key);
    return descriptor !== undefined && 'value' in descriptor && reaches({ value: descriptor.value, target, visited });
  });
}

describe('an installed module that keeps state', () => {
  const keeperBytes = (): Buffer => readFileSync(KEEPER_WASM);

  function installed(capabilities: unknown): string {
    const bytes = keeperBytes();
    const dir = mkdtempSync(join(tmpdir(), 'lf-embed-state-'));
    const manifest = { name: KEEPER, protocol: 2, runs: 'component', version: '0.1.0', ...(capabilities !== undefined ? { capabilities } : {}) };
    const entry = {
      checksum: `sha256:${createHash('sha256').update(bytes).digest('hex')}`,
      digest: `sha256:${'a'.repeat(64)}`,
      manifest,
      range: '0.1',
      source: 'ghcr.io/listen-fire/modules/keeper',
      version: '0.1.0',
    };
    writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 2, modules: { [KEEPER]: entry } }, null, 2));
    const folder = join(dir, 'lf-modules', '@lf', 'keeper');
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(manifest, null, 2));
    writeFileSync(join(folder, 'module.wasm'), bytes);
    return join(dir, 'lf-modules');
  }

  it('loads when its lock manifest declares state, and keeps state under its package', async () => {
    const [loaded, ...more] = await loadInstalledModules(installed(['state']));
    expect(more).toEqual([]);
    expect(loaded?.package).toBe(KEEPER);
    expect(loaded !== undefined && 'module' in loaded ? loaded.module.statePackage : undefined).toBe(KEEPER);
  });

  it('is refused when its lock manifest declares nothing, as its component imports state', async () => {
    await expect(loadInstalledModules(installed(undefined))).rejects.toThrow(
      'module "@lf/keeper" declares capabilities [] in its package, but its component imports [state]: rebuild it with the module kit, or correct lf.capabilities',
    );
  });

  it('declaring connect reads ready, and the loader refuses it by name', async () => {
    await expect(loadInstalledModules(installed(['connect']))).rejects.toThrow('lf.capabilities names "connect", which this module-kit does not lend (it lends: state, models, and files when the host is given a file store (fileStore))');
  });
});

/** A wait a test opens by hand: `reached` settles once something is holding on it. */
function gate(): { reached: Promise<void>; open: () => void; hold: () => Promise<void> } {
  let open = () => {};
  let reach = () => {};
  const opened = new Promise<void>((done) => (open = done));
  const reached = new Promise<void>((done) => (reach = done));
  return {
    reached,
    open,
    hold: () => {
      reach();
      return opened;
    },
  };
}

/** A vault over `inner` that counts the refs it was asked to write, can hold
 *  or refuse a write, and can hold its first read. */
function watchedVault(inner: MemoryVault): {
  vault: MemoryVault;
  writes: string[];
  reads: { count: number };
  refuse: { on: boolean };
  holdWrite: { gate?: ReturnType<typeof gate> };
  holdFirstRead: { gate?: ReturnType<typeof gate> };
} {
  const writes: string[] = [];
  const reads = { count: 0 };
  const refuse = { on: false };
  const holdWrite: { gate?: ReturnType<typeof gate> } = {};
  const holdFirstRead: { gate?: ReturnType<typeof gate> } = {};
  const vault: MemoryVault = {
    put: (ref, fields) => inner.put(ref, fields),
    resolve: async (ref) => {
      reads.count += 1;
      const first = holdFirstRead.gate;
      holdFirstRead.gate = undefined;
      if (first !== undefined) await first.hold();
      return inner.resolve(ref);
    },
    writeBack: async (ref, fields, expectedVersion) => {
      writes.push(ref);
      if (holdWrite.gate !== undefined) await holdWrite.gate.hold();
      if (refuse.on) throw new Error('connect to vault.internal.example:5432 failed');
      return inner.writeBack(ref, fields, expectedVersion);
    },
  };
  return { vault, writes, reads, refuse, holdWrite, holdFirstRead };
}

const NO_STATE_ID = 'credential "token" has no state id, so it keeps no module state: the host that keeps the credential gives it one, in its field lf_state_id';

/** A keeper connection made by an earlier release (its vault record has no
 *  state id), and a host started afterwards over the same store, as a program
 *  that embeds this one would start it. */
async function olderConnection(options: { module?: AdapterModuleDefinition; credential?: Record<string, string>; tenant?: string; name?: string } = {}): Promise<{ made: Keeping; watch: ReturnType<typeof watchedVault>; warnings: string[]; later: Keeping; ref: string }> {
  const { module = keeper, credential = { token: 'one' }, tenant = 'acme', name = 'k1' } = options;
  const made = keeping({ modules: [module] });
  await made.host.connect(tenant, { name, module, credential });
  if (module !== airtable) await saveLook({ k: made, tenant, name });
  const ref = await refOf({ k: made, tenant, name });
  made.vault.put(ref, credential);
  const watch = watchedVault(made.vault);
  const warnings: string[] = [];
  const later = keeping({ modules: [module], store: made.store, vault: watch.vault, raw: made.raw, log: { warn: (message) => warnings.push(message) } });
  return { made, watch, warnings, later, ref };
}

describe('a connection made before module state is given its state id when a module that keeps state is loaded on it', () => {
  it('the first run is lent state; the record keeps its other fields and holds one id; a second host sees the values under that id', async () => {
    const { later, watch, made } = await olderConnection({ credential: { token: 'one', region: 'eu' } });
    expect(await reads({ k: later, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const fields = await storedFields({ k: later, tenant: 'acme', name: 'k1' });
    expect(fields).toEqual({ token: 'one', region: 'eu', lf_state_id: expect.stringMatching(/^[0-9a-f-]{36}$/) });
    expect(watch.writes).toHaveLength(1);
    const again = keeping({ store: made.store, vault: watch.vault, raw: made.raw });
    expect(await reads({ k: again, tenant: 'acme', name: 'k1' })).toBe('reads=4');
    expect((await storedFields({ k: again, tenant: 'acme', name: 'k1' })).lf_state_id).toBe(fields.lf_state_id);
    expect(watch.writes).toHaveLength(1);
  });

  it('an OAuth connection keeps its tokens and is asked for no sign in', async () => {
    const oauth = oauthKeeper();
    const tokens = { access_token: 'first', refresh_token: 'refresh-one', expires_at: '2999-01-01T00:00:00.000Z' };
    const { later } = await olderConnection({ module: oauth, credential: tokens });
    expect(await reads({ k: later, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const { lf_state_id: id, ...rest } = await storedFields({ k: later, tenant: 'acme', name: 'k1' });
    expect(rest).toEqual(tokens);
    expect(id).toMatch(/^[0-9a-f-]{36}$/);
  });

  it('two runs started at once make one id between them', async () => {
    const { later, watch } = await olderConnection();
    watch.holdWrite.gate = undefined;
    const ran = await Promise.all([reads({ k: later, tenant: 'acme', name: 'k1' }), reads({ k: later, tenant: 'acme', name: 'k1' })]);
    expect(watch.writes).toHaveLength(1);
    expect(ran.sort()).toEqual(['reads=2', 'reads=4']);
  });

  it('a connect that lands while a load makes its id leaves the connect record, and the id the connect wrote', async () => {
    const { later, watch } = await olderConnection();
    const held = gate();
    watch.holdWrite.gate = held;
    const running = later.host.run('acme', { program: 'look_k1' });
    await held.reached;
    const connecting = later.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'two' } });
    held.open();
    await Promise.all([running, connecting]);
    const fields = await storedFields({ k: later, tenant: 'acme', name: 'k1' });
    expect(fields.token).toBe('two');
    expect(fields.lf_state_id).toMatch(/^[0-9a-f-]{36}$/);
    expect(watch.writes).toHaveLength(1);
  });

  it('a disconnect ahead of a load leaves no id for the connection that is gone', async () => {
    const { later, watch, ref } = await olderConnection();
    const held = gate();
    watch.holdFirstRead.gate = held;
    const disconnecting = later.host.disconnect('acme', 'k1');
    await held.reached;
    const running = later.host.run('acme', { program: 'look_k1' }).catch(() => []);
    held.open();
    await Promise.all([disconnecting, running]);
    expect((await later.store.connections.list('acme')).map((connection) => connection.name)).toEqual([]);
    expect(watch.writes).toEqual([]);
    expect((await watch.vault.resolve(ref))?.fields.lf_state_id).toBeUndefined();
  });

  it('a vault whose write rejects: the stateful call is refused by name, one warning that names no vault text, and the next load tries again', async () => {
    const { later, watch, warnings } = await olderConnection();
    watch.refuse.on = true;
    await expect(later.host.run('acme', { program: 'look_k1' })).rejects.toThrow(NO_STATE_ID);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toContain('k1');
    expect(warnings[0]).not.toContain('vault.internal.example');
    expect(warnings[0]).not.toContain('5432');
    await expect(later.host.run('acme', { program: 'look_k1' })).rejects.toThrow(NO_STATE_ID);
    expect(warnings).toHaveLength(1);
    watch.refuse.on = false;
    expect(await reads({ k: later, tenant: 'acme', name: 'k1' })).toBe('reads=2');
  });

  it('a module that keeps no state: its older connection record is not written', async () => {
    const { later, watch, ref } = await olderConnection({ module: airtable, credential: { access_token: 'fake' }, name: 'crm' });
    await later.host.catalog('acme');
    expect(watch.writes).toEqual([]);
    expect(await watch.vault.resolve(ref).then((record) => record?.fields)).toEqual({ access_token: 'fake' });
  });

  it('two hosts of different tenants over one vault each write only their own tenant record', async () => {
    const acme = keeping();
    const globex = keeping({ vault: acme.vault, raw: acme.raw });
    await acme.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await globex.host.connect('globex', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await saveLook({ k: acme, tenant: 'acme', name: 'k1' });
    await saveLook({ k: globex, tenant: 'globex', name: 'k1' });
    const acmeRef = await refOf({ k: acme, tenant: 'acme', name: 'k1' });
    const globexRef = await refOf({ k: globex, tenant: 'globex', name: 'k1' });
    acme.vault.put(acmeRef, { token: 'one' });
    acme.vault.put(globexRef, { token: 'one' });
    const watch = watchedVault(acme.vault);
    const acmeLater = keeping({ store: acme.store, vault: watch.vault, raw: acme.raw });
    const globexLater = keeping({ store: globex.store, vault: watch.vault, raw: acme.raw });
    await reads({ k: acmeLater, tenant: 'acme', name: 'k1' });
    expect(watch.writes).toEqual([acmeRef]);
    expect((await acme.vault.resolve(globexRef))?.fields.lf_state_id).toBeUndefined();
    await reads({ k: globexLater, tenant: 'globex', name: 'k1' });
    expect(watch.writes).toEqual([acmeRef, globexRef]);
    expect((await acme.vault.resolve(globexRef))?.fields.lf_state_id).not.toBe((await acme.vault.resolve(acmeRef))?.fields.lf_state_id);
  });

  it.each([
    ['an empty text', '{"token":"one","lf_state_id":""}'],
    ['a number', '{"token":"one","lf_state_id":5}'],
  ])('%s in the id field is no id', async (_, record) => {
    const { later, watch, ref } = await olderConnection();
    watch.vault.put(ref, JSON.parse(record));
    expect(await reads({ k: later, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect((await storedFields({ k: later, tenant: 'acme', name: 'k1' })).lf_state_id).toMatch(/^[0-9a-f-]{36}$/);
    expect(watch.writes).toHaveLength(1);
  });
});

/** A vault over `inner` whose conditional writes answer as another process's would: each is a version conflict, and `winner` says what the record holds by the time the answer arrives. */
function conflictingVault(inner: MemoryVault, options: { conflicts: number; winnerOn?: number; winner?: string }): { vault: MemoryVault; offered: string[] } {
  const offered: string[] = [];
  let conflicts = 0;
  const vault: MemoryVault = {
    put: (ref, fields) => inner.put(ref, fields),
    resolve: (ref) => inner.resolve(ref),
    writeBack: async (ref, fields, expectedVersion) => {
      const offer = fields.lf_state_id;
      if (offer !== undefined) offered.push(offer);
      if (conflicts >= options.conflicts) return inner.writeBack(ref, fields, expectedVersion);
      conflicts += 1;
      const current = await inner.resolve(ref);
      if (current === null) return { kind: 'missing' };
      const changed = { ...current.fields, region: `changed-${conflicts}`, ...(options.winner !== undefined && conflicts === (options.winnerOn ?? 1) ? { lf_state_id: options.winner } : {}) };
      return { kind: 'conflict', current: inner.put(ref, changed) };
    },
  };
  return { vault, offered };
}

/** A store over `inner` that notes the state ids calls were made under. */
function notingIds(inner: ModuleStateStore): { store: ModuleStateStore; ids: { get(): string[] } } {
  const ids = new Set<string>();
  return {
    ids: { get: () => [...ids] },
    store: {
      get: (at, key) => (ids.add(at.stateId), inner.get(at, key)),
      entries: (at, prefix, after) => (ids.add(at.stateId), inner.entries(at, prefix, after)),
      write: (at, change) => (ids.add(at.stateId), inner.write(at, change)),
      deleteState: (of) => (ids.add(of.stateId), inner.deleteState(of)),
      deleteModule: (of) => inner.deleteModule(of),
    },
  };
}

describe('the id step when the vault answers with a version conflict', () => {
  async function older(vaultOf: (inner: MemoryVault) => MemoryVault) {
    const made = await olderConnection();
    const warnings: string[] = [];
    const noted = notingIds(made.made.raw);
    const later = keeping({ store: made.made.store, vault: vaultOf(made.made.vault), raw: made.made.raw, moduleState: noted.store, log: { warn: (message) => warnings.push(message) } });
    return { ...made, later, warnings, noted };
  }

  it("one conflict that brings another process's id: that id is used, and the loser's id is never used for a store call", async () => {
    let conflicting: ReturnType<typeof conflictingVault> | undefined;
    const { later, warnings, noted } = await older((inner) => (conflicting = conflictingVault(inner, { conflicts: 1, winner: 'winner-id' })).vault);
    expect(await reads({ k: later, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect((await storedFields({ k: later, tenant: 'acme', name: 'k1' })).lf_state_id).toBe('winner-id');
    expect(conflicting?.offered).toHaveLength(1);
    expect(noted.ids.get()).toEqual(['winner-id']);
    expect(warnings).toEqual([]);
  });

  it('one conflict that brings no id, then a write that lands: the second try is the id used', async () => {
    let conflicting: ReturnType<typeof conflictingVault> | undefined;
    const { later, warnings, noted } = await older((inner) => (conflicting = conflictingVault(inner, { conflicts: 1 })).vault);
    expect(await reads({ k: later, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(conflicting?.offered).toHaveLength(2);
    expect(noted.ids.get()).toEqual([conflicting?.offered[1]]);
    expect(warnings).toEqual([]);
  });

  it('three conflicts, the last bringing an id: that id is used, with no warning', async () => {
    const { later, warnings, noted } = await older((inner) => conflictingVault(inner, { conflicts: 3, winnerOn: 3, winner: 'winner-id' }).vault);
    expect(await reads({ k: later, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(noted.ids.get()).toEqual(['winner-id']);
    expect(warnings).toEqual([]);
  });

  it('three conflicts and no id: one warning, and the load goes on without an id', async () => {
    const { later, warnings } = await older((inner) => conflictingVault(inner, { conflicts: 6 }).vault);
    await expect(later.host.run('acme', { program: 'look_k1' })).rejects.toThrow(NO_STATE_ID);
    await expect(later.host.run('acme', { program: 'look_k1' })).rejects.toThrow(NO_STATE_ID);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toContain('the vault kept changing the record');
  });

  it('a connections list that rejects inside the id step: the load goes on without an id, one warning, no text of the rejection', async () => {
    const made = await olderConnection();
    const warnings: string[] = [];
    let lists = 0;
    const { connections } = made.made.store;
    const store: EmbeddedHostStore = {
      ...made.made.store,
      connections: {
        ...connections,
        list: async (tenant) => {
          lists += 1;
          if (lists === 2) throw new Error('connect to db.internal.example:5432 failed');
          return connections.list(tenant);
        },
      },
    };
    const later = keeping({ store, vault: made.watch.vault, raw: made.made.raw, log: { warn: (message) => warnings.push(message) } });
    await expect(later.host.catalog('acme')).rejects.toThrow(NO_STATE_ID);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toContain('the vault rejected the write');
    expect(warnings[0]).not.toContain('db.internal.example');
    expect(made.watch.writes).toEqual([]);
  });
});

describe('a cached load follows the vault record it was built from', () => {
  const TOKENS = { access_token: 'first', refresh_token: 'refresh-one', expires_at: '2999-01-01T00:00:00.000Z' };

  /** Two hosts over one vault and one store, standing in for two server processes; `first` reads through a counting vault. */
  async function twoHosts(options: { builds: { count: number } }) {
    const module = oauthKeeper();
    const a = keeping({ modules: [module] });
    await a.host.connect('acme', { name: 'k1', module, credential: TOKENS });
    await saveLook({ k: a, tenant: 'acme', name: 'k1' });
    const watch = watchedVault(a.vault);
    const first = keeping({ modules: [module], store: a.store, vault: watch.vault, raw: a.raw, builds: options.builds });
    const second = keeping({ modules: [module], store: a.store, vault: a.vault, raw: a.raw });
    return { first, second, module, watch, raw: a.raw };
  }

  it("another process's connect again: this process's next run uses the new credential and the new id, and writes nothing under the old id", async () => {
    const builds = { count: 0 };
    const { first, second, module, raw } = await twoHosts({ builds });
    expect(await reads({ k: first, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const oldId = await stateIdOf({ k: first, tenant: 'acme', name: 'k1' });
    await second.host.connect('acme', { name: 'k1', module, credential: { ...TOKENS, access_token: 'second' } });
    const newId = await stateIdOf({ k: first, tenant: 'acme', name: 'k1' });
    expect(newId).not.toBe(oldId);
    expect(await reads({ k: first, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    expect(await keysOf(raw, { tenant: 'acme', stateId: oldId })).toEqual([]);
    expect(builds.count).toBe(2);
  });

  it('with no change to the record the cached load is reused', async () => {
    const builds = { count: 0 };
    const { first } = await twoHosts({ builds });
    await reads({ k: first, tenant: 'acme', name: 'k1' });
    await reads({ k: first, tenant: 'acme', name: 'k1' });
    await reads({ k: first, tenant: 'acme', name: 'k1' });
    expect(builds.count).toBe(1);
  });

  it('a token refresh this process stored does not make its next run rebuild the module; a write by another host does', async () => {
    const builds = { count: 0 };
    const module = oauthKeeper();
    const refreshes: string[] = [];
    const tokenEndpoint = jest.spyOn(globalThis, 'fetch').mockImplementation(async () => {
      refreshes.push('refreshed');
      return new Response(JSON.stringify({ access_token: 'second', expires_in: 3600, refresh_token: 'refresh-two' }), { headers: { 'content-type': 'application/json' } });
    });
    try {
      const a = keeping({ modules: [module] });
      await a.host.connect('acme', { name: 'k1', module, credential: { ...TOKENS, client_id: 'app', client_secret: 'app-secret' } });
      await saveLook({ k: a, tenant: 'acme', name: 'k1' });
      // Saving loaded the module here; the token is about to expire only for the host under test.
      a.vault.put(await refOf({ k: a, tenant: 'acme', name: 'k1' }), { ...(await storedFields({ k: a, tenant: 'acme', name: 'k1' })), expires_at: new Date(Date.now() + 5_000).toISOString() });
      const first = keeping({ modules: [module], store: a.store, vault: a.vault, raw: a.raw, builds });
      await first.host.run('acme', { program: 'look_k1' });
      expect(refreshes.length).toBeGreaterThan(0);
      const refreshed = refreshes.length;
      expect((await storedFields({ k: first, tenant: 'acme', name: 'k1' })).access_token).toBe('second');
      await first.host.run('acme', { program: 'look_k1' });
      await first.host.run('acme', { program: 'look_k1' });
      expect(builds.count).toBe(1);
      expect(refreshes.length).toBe(refreshed);
      const ref = await refOf({ k: first, tenant: 'acme', name: 'k1' });
      const seen = await a.vault.resolve(ref);
      expect((await a.vault.writeBack(ref, { region: 'eu' }, seen?.version ?? '')).kind).toBe('written');
      await first.host.run('acme', { program: 'look_k1' });
      expect(builds.count).toBe(2);
    } finally {
      tokenEndpoint.mockRestore();
    }
  });

  it("a load that made its record's state id reads the vault record once, not once more for its version", async () => {
    const { later, watch } = await olderConnection();
    await later.host.run('acme', { program: 'look_k1' });
    // The id step's read, the credential's own first read, and the version check of the run's second resolve: the build makes no read of its own.
    expect(watch.reads.count).toBe(3);
  });

  it('a run that reuses a load makes one vault read for the check', async () => {
    const { first, watch } = await twoHosts({ builds: { count: 0 } });
    await first.host.run('acme', { program: 'look_k1' });
    const before = watch.reads.count;
    await first.host.run('acme', { program: 'look_k1' });
    expect(watch.reads.count - before).toBe(1);
  });
});

describe('a connect that replaces a module that is no longer registered', () => {
  it('deletes the old values all the same: a delete is by state id, across modules, so it needs no module registered', async () => {
    const gone = keeperAs({ adapterType: '@lf/gone' });
    const made = keeping({ modules: [gone] });
    await made.host.connect('acme', { name: 'k1', module: gone, credential: { token: 'one' } });
    const oldId = await stateIdOf({ k: made, tenant: 'acme', name: 'k1' });
    await limitedModuleState(made.raw).set({ tenant: 'acme', stateId: oldId, module: '@lf/gone' }, 'kept', '1');
    const warnings: string[] = [];
    const later = keeping({ store: made.store, vault: made.vault, raw: made.raw, log: { warn: (message) => warnings.push(message) } });
    await later.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'two' } });
    expect(warnings).toEqual([]);
    expect(await keysIn(made.raw, { tenant: 'acme', stateId: oldId, module: '@lf/gone' })).toEqual([]);
    expect(await stateIdOf({ k: later, tenant: 'acme', name: 'k1' })).not.toBe(oldId);
  });
});

describe('a disconnect of a connection whose module is no longer registered', () => {
  it('deletes the kept values all the same, as a connect does', async () => {
    const gone = keeperAs({ adapterType: '@lf/gone' });
    const made = keeping({ modules: [gone] });
    await made.host.connect('acme', { name: 'k1', module: gone, credential: { token: 'one' } });
    const oldId = await stateIdOf({ k: made, tenant: 'acme', name: 'k1' });
    await limitedModuleState(made.raw).set({ tenant: 'acme', stateId: oldId, module: '@lf/gone' }, 'kept', '1');
    const warnings: string[] = [];
    const later = keeping({ store: made.store, vault: made.vault, raw: made.raw, log: { warn: (message) => warnings.push(message) } });
    await later.host.disconnect('acme', 'k1');
    expect(warnings).toEqual([]);
    expect(await keysIn(made.raw, { tenant: 'acme', stateId: oldId, module: '@lf/gone' })).toEqual([]);
    expect((await later.store.connections.list('acme')).map((connection) => connection.name)).toEqual([]);
  });
});

describe('a connect that drops the credential', () => {
  it("ends the credential's state then, so a disconnect after it has nothing left to miss", async () => {
    const k = keeping();
    await k.host.connect('acme', { name: 'k1', module: keeper, credential: { token: 'one' } });
    await saveLook({ k, tenant: 'acme', name: 'k1' });
    expect(await reads({ k, tenant: 'acme', name: 'k1' })).toBe('reads=2');
    const old = await stateIdOf({ k, tenant: 'acme', name: 'k1' });
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual(['reads']);
    await k.host.connect('acme', { name: 'k1', module: keeper });
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual([]);
    await k.host.disconnect('acme', 'k1');
    expect(await keysOf(k.raw, { tenant: 'acme', stateId: old })).toEqual([]);
  });
});
