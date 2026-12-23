// A component that offers functions, loaded by the Node loader as a plugin module definition: its
// declared inputs reach the host as declared, and a call reaches the component with what it was
// sent. The adapter loaders keep answering adapters.

import { readFileSync } from 'node:fs';
import path from 'node:path';


import { loadComponentBytes, loadModuleBytes } from '../component_host';
import { noCredential, refusingFiles, refusingKv } from '../in_process';
import { pluginsInProcess } from '../in_process_adapter';
import { limitedModuleState, memoryModuleState } from '../module_state';
import { memoryFileStore } from '../file_store';
import { inCallOrigin } from '../state_lending';
import { HAND_PLUGINS } from './fixtures/handspec/spec';

jest.setTimeout(180_000);

const REPO = path.resolve(__dirname, '../../..');
const bytesOf = (...parts: string[]) => new Uint8Array(readFileSync(path.join(REPO, ...parts)));
const quiet = { debug: () => undefined, info: () => undefined, warn: () => undefined, error: () => undefined };
const host = {
  tenant: 't',
  credential: noCredential('none'),
  log: quiet,
  files: refusingFiles('none'),
  kv: refusingKv('none'),
  validateResults: true,
};

const asPlugin = async (loading: ReturnType<typeof loadModuleBytes>) => {
  const definition = await loading;
  if (definition.kind !== 'plugin') throw new Error(`expected a plugin definition, got ${definition.kind}`);
  return definition;
};

describe('@lf/pdf, loaded by loadModuleBytes', () => {
  const pdf = () => bytesOf('modules/pdf/dist/pdf.wasm');
  const loadPdf = () => asPlugin(loadModuleBytes(pdf(), { name: 'pdf', shown: 'pdf.wasm', reaches: [] }));

  it('loads @lf/pdf as a plugin definition named by the install, the package beside it', async () => {
    const definition = await loadPdf();
    expect(definition.name).toBe('pdf');
    expect(definition.package).toBe('@lf/pdf');
    expect(definition.declared?.package).toBe('@lf/pdf');
    expect(definition.declared?.plugins.map((plugin) => plugin.name)).toEqual(['render']);
    expect(definition.credentials).toEqual([]);
  });

  it('renders the bytes the pdf module pins', async () => {
    const definition = await loadPdf();
    const text = readFileSync(path.join(REPO, 'modules/pdf/__test__/__fixtures__/short.txt'), 'utf8');
    const answer = await pluginsInProcess(definition, host).invoke({ name: 'render', config: { text }, extractedContext: {} });
    expect(answer.files?.value?.base64).toBe(readFileSync(path.join(REPO, 'modules/pdf/__test__/__fixtures__/short.pdf')).toString('base64'));
  });

  it('does not say it moves files or keeps state when its component does not', async () => {
    const definition = await loadPdf();
    expect(definition).not.toHaveProperty('movesFiles');
    expect(definition).not.toHaveProperty('statePackage');
  });

  it('refuses a plugin that declares it asks for a model when its component does not import the models door', async () => {
    await expect(loadModuleBytes(pdf(), { name: 'pdf', shown: 'pdf.wasm', reaches: [], declared: { package: '@lf/pdf', capabilities: ['models'] } })).rejects.toThrow(
      'module "@lf/pdf" declares capabilities [models] in its package, but its component imports []: rebuild it with the module kit, or correct lf.capabilities',
    );
  });

  it('two installs of one package are two definitions with two names and one package', async () => {
    const first = await asPlugin(loadModuleBytes(pdf(), { name: 'pdf-a', shown: 'a', reaches: [] }));
    const second = await asPlugin(loadModuleBytes(pdf(), { name: 'pdf-b', shown: 'b', reaches: [] }));
    expect([first.name, second.name]).toEqual(['pdf-a', 'pdf-b']);
    expect([first.package, second.package]).toEqual(['@lf/pdf', '@lf/pdf']);
  });
});

describe('a manifest written by hand, not by the TypeScript kit', () => {
  const load = () => asPlugin(loadModuleBytes(bytesOf('packages/module-kit/__test__/fixtures/handspec/handspec.wasm'), { name: 'handspec', shown: 'handspec.wasm' }));

  it('loads, and the spec that reaches the host is the manifest\'s, deep equal', async () => {
    const definition = await load();
    expect(definition.declared).toEqual(HAND_PLUGINS);
    expect(pluginsInProcess(definition, host).manifest.plugins).toEqual(HAND_PLUGINS);
  });

  it('keeps the order of `args`, an input with no type, an open option set, an unordered list, a tuple and an effect no kit emits', async () => {
    const spec = (await load()).declared?.plugins[0]?.spec;
    expect(spec?.args).toEqual(['second', 'first', 'ghost', 'extras']);
    expect(spec?.argTypes).toMatchObject({ first: { open: true }, second: { unordered: true }, extras: { kind: 'tuple' } });
    expect(spec?.argTypes).not.toHaveProperty('ghost');
    expect(spec?.effects).toEqual({ reads: ['the web'], teleports: true });
  });
});

describe('a plugin that takes a record with a member a call may leave out', () => {
  const loadPlugger = () => asPlugin(loadModuleBytes(bytesOf('packages/module-kit/__test__/fixtures/plugger/plugger.wasm'), { name: 'plugger', shown: 'plugger.wasm' }));

  it('loads with the spec as the component sent it, the record input and its optional member included', async () => {
    const spec = (await loadPlugger()).declared?.plugins[0]?.spec;
    expect(spec?.args).toEqual(['input', 'rounding']);
    expect(spec?.requiredArgs).toEqual(['input']);
    expect(spec?.pure).toBe(true);
    expect(spec?.maxAgeSeconds).toBe(60);
    expect(spec?.priced).toBe(false);
    expect(spec?.argTypes?.input).toEqual({
      kind: 'dict',
      of: 'json',
      shape: { amount: 'number', base: 'text', note: { kind: 'maybeAbsent', of: 'text' } },
    });
  });

  it('is sent the record as the call wrote it, with the optional member left out', async () => {
    const answer = await pluginsInProcess(await loadPlugger(), host).invoke({
      name: 'convert',
      config: { input: { amount: 1, base: 'PLN' } },
      extractedContext: {},
    });
    expect(answer.data).toEqual({ value: JSON.stringify({ input: { amount: 1, base: 'PLN' } }) });
  });
});

describe('what a plugin component is lent is what an adapter component is', () => {
  const load = () => asPlugin(loadModuleBytes(bytesOf('packages/module-kit/__test__/fixtures/plugkeeper/plugkeeper.wasm'), { name: 'plugkeeper', shown: 'plugkeeper.wasm', declared: { package: '@acme/plugkeeper', capabilities: ['state', 'files'] } }));
  const fields = new Map([['token', 't'], ['lf_state_id', 's1']]);
  const credential = { name: 'token', fields: async () => Object.fromEntries(fields), update: async () => {} };
  const lent = (fileStore = memoryFileStore()) => ({ ...host, credential, moduleState: limitedModuleState(memoryModuleState()), fileStore });

  it('says it keeps state and moves files', async () => {
    const definition = await load();
    expect(definition.statePackage).toBe('@acme/plugkeeper');
    expect(definition.movesFiles).toBe(true);
  });

  it('keeps state across two calls of a run', async () => {
    const instance = pluginsInProcess(await load(), lent());
    const count = () => inCallOrigin({ kind: 'run', runId: 'r1' }, () => instance.invoke({ name: 'count', config: {}, extractedContext: {} }));
    expect((await count()).data).toEqual({ value: 1 });
    expect((await count()).data).toEqual({ value: 2 });
  });

  it('refuses state to a call that carries no credential state id, as an adapter is', async () => {
    const instance = pluginsInProcess(await load(), { ...lent(), credential: { ...credential, fields: async () => ({ token: 't' }) } });
    await expect(inCallOrigin({ kind: 'run', runId: 'r1' }, () => instance.invoke({ name: 'count', config: {}, extractedContext: {} }))).rejects.toThrow('has no state id');
  });

  it('moves a file through the store the host gives', async () => {
    const stored: string[] = [];
    const inner = memoryFileStore();
    const fileStore = { ...inner, store: async (input: Parameters<typeof inner.store>[0]) => { stored.push(`${input.tenant}:${input.name}`); return inner.store(input); } };
    const instance = pluginsInProcess(await load(), lent(fileStore));
    const answer = await inCallOrigin({ kind: 'run', runId: 'r1' }, () => instance.invoke({ name: 'keep', config: {}, extractedContext: {} }));
    expect(answer.data).toEqual({ value: 'kept.txt' });
    expect(stored).toEqual(['t:kept.txt']);
  });
});

describe('a plugin called for two tenants reaches the state and files of its own', () => {
  const load = () => asPlugin(loadModuleBytes(bytesOf('packages/module-kit/__test__/fixtures/plugkeeper/plugkeeper.wasm'), { name: 'plugkeeper', shown: 'plugkeeper.wasm', declared: { package: '@acme/plugkeeper', capabilities: ['state', 'files'] } }));
  // The same state id for both tenants: only the tenant tells their state apart.
  const credential = { name: 'token', fields: async () => ({ token: 't', lf_state_id: 's1' }), update: async () => {} };
  const run = (instance: ReturnType<typeof pluginsInProcess>, name: string) => inCallOrigin({ kind: 'run', runId: 'r1' }, () => instance.invoke({ name, config: {}, extractedContext: {} }));

  it('keeps one count for each tenant, though both carry one state id', async () => {
    const definition = await load();
    const moduleState = limitedModuleState(memoryModuleState());
    const mine = pluginsInProcess(definition, { ...host, tenant: 'a', credential, moduleState, fileStore: memoryFileStore() });
    const theirs = pluginsInProcess(definition, { ...host, tenant: 'b', credential, moduleState, fileStore: memoryFileStore() });
    expect((await run(mine, 'count')).data).toEqual({ value: 1 });
    expect((await run(mine, 'count')).data).toEqual({ value: 2 });
    expect((await run(theirs, 'count')).data).toEqual({ value: 1 });
    expect((await run(mine, 'count')).data).toEqual({ value: 3 });
  });

  it('stores each tenant\'s file for that tenant, in a store they share', async () => {
    const definition = await load();
    const inner = memoryFileStore();
    const stored: string[] = [];
    const fileStore = { ...inner, store: async (input: Parameters<typeof inner.store>[0]) => { stored.push(input.tenant); return inner.store(input); } };
    for (const tenant of ['a', 'b', 'a']) await run(pluginsInProcess(definition, { ...host, tenant, credential, moduleState: limitedModuleState(memoryModuleState()), fileStore }), 'keep');
    expect(stored).toEqual(['a', 'b', 'a']);
  });
});

describe('the adapter loaders', () => {
  it('still answer adapters only', async () => {
    await expect(loadComponentBytes(bytesOf('modules/pdf/dist/pdf.wasm'), { name: 'pdf', shown: 'pdf.wasm', reaches: [] })).rejects.toThrow(
      'module "pdf" offers functions (a plugin module), and loadComponentModule and loadComponentBytes answer adapters: load it with loadModuleBytes',
    );
  });

  it('give the definition loadModuleBytes gives for an adapter component, the same one', async () => {
    const filekeeper = bytesOf('packages/module-kit/__test__/fixtures/filekeeper/filekeeper.wasm');
    const options = { name: 'filer', shown: 'filekeeper.wasm', declared: { package: '@acme/filer', capabilities: ['files'] } };
    const adapter = await loadComponentBytes(filekeeper, options);
    const loaded = await loadModuleBytes(filekeeper, options);
    expect(loaded.kind).toBe('adapter');
    expect(loaded).toBe(adapter);
  });
});
