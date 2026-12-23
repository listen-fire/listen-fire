// A module that offers functions (a plugin module), in the embedded host: passed in `modules` as an
// adapter is, listed in the catalog under its package, checked as a function is and run through
// `llm.transforms`. A function that makes a file has it kept by the host's file store.

import { readFileSync } from 'node:fs';
import path from 'node:path';

import { loadModuleBytes } from 'module-kit/component_host';
import { noCredential, pluginsInProcess, refusingFiles, refusingKv } from 'module-kit';
import { pluginProgramName, type FileRef } from 'engine-contracts';
import type { ModuleFileStore, ModuleLog, PluginModuleDefinition } from 'module-kit';

import { createEmbeddedHost, memoryFileStore, type EmbeddedHost } from '..';
import { pluginInvoker, pluginTable } from '../plugins';
import { HAND_PLUGINS } from '../../module-kit/__test__/fixtures/handspec/spec';

jest.setTimeout(180_000);

const REPO = path.resolve(__dirname, '../../..');
const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const bytesOf = (...parts: string[]) => new Uint8Array(readFileSync(path.join(REPO, ...parts)));

const PDF = '@lf/pdf';
const RENDER = readFileSync(path.join(REPO, 'modules/pdf/kit-calls/render.mvt'), 'utf8');

async function loadPlugin(bytes: Uint8Array, name: string): Promise<PluginModuleDefinition> {
  const definition = await loadModuleBytes(bytes, { name, shown: `${name}.wasm`, reaches: [] });
  if (definition.kind !== 'plugin') throw new Error(`${name} loaded as ${definition.kind}`);
  return definition;
}
const pdf = () => loadPlugin(bytesOf('modules/pdf/dist/pdf.wasm'), 'pdf');
const plugger = () => loadPlugin(bytesOf('packages/module-kit/__test__/fixtures/plugger/plugger.wasm'), 'plugger');

/** What `render` answers for `text`, called directly: the bytes a run's stored file must equal. */
async function renderedBy(definition: PluginModuleDefinition, text: string): Promise<Buffer> {
  const host = { tenant: 't', credential: noCredential('none'), log: SILENT, files: refusingFiles('none'), kv: refusingKv('none'), validateResults: true };
  const answer = await pluginsInProcess(definition, host).invoke({ name: 'render', config: { text, name: 'update' }, extractedContext: {} });
  const base64 = answer.files?.value?.base64;
  if (base64 === undefined) throw new Error('render answered no file');
  return Buffer.from(base64, 'base64');
}

/** A store that keeps what is put in it and says what was. */
function watched(): ModuleFileStore & { stored: Array<{ tenant: string; name: string; bytes: Buffer }> } {
  const inner = memoryFileStore();
  const stored: Array<{ tenant: string; name: string; bytes: Buffer }> = [];
  return {
    stored,
    store: async (input) => {
      const parts: Uint8Array[] = [];
      const file = await inner.store({
        ...input,
        body: (async function* () {
          for await (const chunk of input.body) {
            parts.push(chunk);
            yield chunk;
          }
        })(),
      });
      stored.push({ tenant: input.tenant, name: input.name, bytes: Buffer.concat(parts) });
      return file;
    },
    read: (input) => inner.read(input),
    remove: (input) => inner.remove(input),
  };
}

const errorOf = (outcome: { ok: boolean } | undefined): string => (outcome !== undefined && 'error' in outcome && typeof outcome.error === 'string' ? outcome.error : '');

async function saved(host: EmbeddedHost, tenant: string, source: string) {
  const answer = await host.save(tenant, { name: 'render', source });
  return answer.saved ? [] : answer.problems;
}

describe('a plugin module in the embedded host', () => {
  it('a program checks and runs pdf.render', async () => {
    const definition = await pdf();
    const fileStore = watched();
    const host = createEmbeddedHost({ modules: [{ plugin: definition, package: PDF }], fileStore, moduleHost: () => ({ log: SILENT }) });
    expect(await saved(host, 'acme', RENDER)).toEqual([]);
    const [ran, ...more] = await host.run('acme', { program: 'render' });
    expect(more).toEqual([]);
    expect(ran?.outcome).toMatchObject({ ok: true });
    expect(fileStore.stored).toHaveLength(1);
    expect(fileStore.stored[0]).toMatchObject({ tenant: 'acme', name: 'update.pdf' });
    expect(fileStore.stored[0]?.bytes.equals(await renderedBy(definition, 'Quarterly update'))).toBe(true);
  });

  it('stores a file for the tenant whose run made it, when two tenants run one plugin', async () => {
    const fileStore = watched();
    const host = createEmbeddedHost({ modules: [{ plugin: await pdf(), package: PDF }], fileStore, moduleHost: () => ({ log: SILENT }) });
    for (const tenant of ['acme', 'beta', 'acme']) {
      expect(await saved(host, tenant, RENDER)).toEqual([]);
      const [ran] = await host.run(tenant, { program: 'render' });
      expect(ran?.outcome).toMatchObject({ ok: true });
    }
    expect(fileStore.stored.map((file) => file.tenant)).toEqual(['acme', 'beta', 'acme']);
  });

  it('lists the plugins in the catalog under their package', async () => {
    const host = createEmbeddedHost({ modules: [{ plugin: await pdf(), package: PDF }], fileStore: memoryFileStore() });
    const { plugins } = await host.catalog('acme');
    expect(Object.keys(plugins)).toEqual(['@lf/pdf/render']);
    expect(plugins['@lf/pdf/render']).toMatchObject({ package: PDF, name: 'render' });
  });

  it('refuses two modules offering one plugin', async () => {
    const definition = await pdf();
    expect(() =>
      createEmbeddedHost({
        modules: [
          { plugin: definition, package: PDF },
          { plugin: definition, package: '@acme/pdf' },
        ],
        fileStore: memoryFileStore(),
      }),
    ).toThrow('two modules offer the plugin "@lf/pdf/render": @lf/pdf and @acme/pdf. Keep one of them.');
  });

  it('refuses two installs of one package, each under its own name', async () => {
    const first = await loadPlugin(bytesOf('modules/pdf/dist/pdf.wasm'), 'pdf-a');
    const second = await loadPlugin(bytesOf('modules/pdf/dist/pdf.wasm'), 'pdf-b');
    expect(() =>
      createEmbeddedHost({
        modules: [
          { plugin: first, package: '@acme/a' },
          { plugin: second, package: '@acme/b' },
        ],
        fileStore: memoryFileStore(),
      }),
    ).toThrow('two modules offer the plugin "@lf/pdf/render": @acme/a and @acme/b. Keep one of them.');
  });

  it('refuses a bare name that two packages offer, as listen-fire does', async () => {
    const stub: PluginModuleDefinition = {
      kind: 'plugin',
      name: '@acme/stub',
      credentials: [],
      plugins: [{ priced: false, signature: { name: 'render', description: 'x', params: [], dataDependency: 'none', additions: {}, effects: {}, output: { kind: 'value', type: { kind: 'string' } } } }],
      create: () => ({ invokePlugin: async () => ({ data: { value: 'x' } }) }),
    };
    const table = pluginTable([
      { plugin: await pdf(), package: PDF },
      { plugin: stub, package: '@acme/stub' },
    ]);
    const invoker = pluginInvoker({ table, tenant: 'acme', instanceOf: () => { throw new Error('not reached'); }, fileStore: undefined, fileLimits: undefined, around: (call) => call() });
    await expect(invoker.invoke({ plugin: 'render', config: {}, extractedContext: {}, budget: { remainingMicrodollars: null } } as Parameters<typeof invoker.invoke>[0])).rejects.toThrow(
      'plugin "render" is served by more than one module (@lf/pdf, @acme/stub): import the module you mean',
    );
  });

  it('lists a manifest written by hand in the catalog as the manifest holds it', async () => {
    const definition = await loadPlugin(bytesOf('packages/module-kit/__test__/fixtures/handspec/handspec.wasm'), 'handspec');
    const host = createEmbeddedHost({ modules: [{ plugin: definition, package: HAND_PLUGINS.package }] });
    const { plugins } = await host.catalog('acme');
    const [declared] = HAND_PLUGINS.plugins;
    const programName = pluginProgramName(declared?.name ?? '');
    expect(Object.keys(plugins)).toEqual([`${HAND_PLUGINS.package}/${programName}`]);
    expect(Object.values(plugins)[0]).toEqual({ ...declared?.spec, package: HAND_PLUGINS.package, name: programName });
  });

  it('refuses plugin modules beside engine.llm.transforms', async () => {
    const definition = await pdf();
    expect(() =>
      createEmbeddedHost({
        modules: [{ plugin: definition, package: PDF }],
        fileStore: memoryFileStore(),
        engine: { llm: { transforms: { invoke: async () => ({ cost: [] }) } } },
      }),
    ).toThrow('createEmbeddedHost was given plugin modules (@lf/pdf) and engine.llm.transforms: pass one of them');
  });

  it('refuses a plugin that answers files when no store is given', async () => {
    const host = createEmbeddedHost({ modules: [{ plugin: await pdf(), package: PDF }], moduleHost: () => ({ log: SILENT }) });
    expect(await saved(host, 'acme', RENDER)).toEqual([]);
    const [ran] = await host.run('acme', { program: 'render' });
    expect(ran?.outcome).toMatchObject({ ok: false });
    expect(errorOf(ran?.outcome)).toBe('@lf/pdf answered a file, and this host was given no file store (fileStore)');
  });

  it('refuses a plugin module that declares a credential', async () => {
    const definition: PluginModuleDefinition = { ...(await pdf()), credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }] };
    expect(() => createEmbeddedHost({ modules: [{ plugin: definition, package: PDF }], fileStore: memoryFileStore() })).toThrow(
      '@lf/pdf declares a credential, and this host runs plugin modules that declare none',
    );
  });

  describe('a plugin file that is not base64 or is too large fails the call by name', () => {
    const stub: PluginModuleDefinition = {
      kind: 'plugin',
      name: '@acme/stub',
      credentials: [],
      plugins: [
        {
          priced: false,
          signature: {
            name: 'render',
            description: 'A file that is not one.',
            params: [{ name: 'text', type: { kind: 'string' }, required: true }],
            dataDependency: 'none',
            additions: {},
            effects: {},
            output: { kind: 'value', type: { kind: 'string' } },
          },
        },
      ],
      create: () => ({ invokePlugin: async () => ({ files: { value: { name: 'stub.bin', base64: '***' } } }) }),
    };
    const PROGRAM = 'import { `@acme/stub` as stub } from plugins\n\nfunction go(run: <manual-[:Invocations]->>) {\n  stub.render("x")\n}\n\nlisten to manual-[:Invocations]-> fire go\n';

    it('not base64', async () => {
      const fileStore = watched();
      const host = createEmbeddedHost({ modules: [{ plugin: stub, package: '@acme/stub' }], fileStore, moduleHost: () => ({ log: SILENT }) });
      expect(await saved(host, 'acme', PROGRAM)).toEqual([]);
      const [ran] = await host.run('acme', { program: 'render' });
      expect(errorOf(ran?.outcome)).toContain('@acme/stub answered the file "value" with bytes that are not base64');
      expect(fileStore.stored).toEqual([]);
    });

    it('over the limit', async () => {
      const fileStore = watched();
      const host = createEmbeddedHost({ modules: [{ plugin: await pdf(), package: PDF }], fileStore, fileLimits: { fileBytes: 10 }, moduleHost: () => ({ log: SILENT }) });
      expect(await saved(host, 'acme', RENDER)).toEqual([]);
      const [ran] = await host.run('acme', { program: 'render' });
      expect(errorOf(ran?.outcome)).toContain('the file "update.pdf" is over the limit of 10 bytes');
      expect(fileStore.stored).toEqual([]);
    });
  });

  it('lends files to a plugin component inside a run: it reads the file it is handed and stores one, as listen-fire lends them', async () => {
    const filer = await loadModuleBytes(bytesOf('packages/module-kit/__test__/fixtures/plugfiler/plugfiler.wasm'), { name: 'plugfiler', shown: 'plugfiler.wasm', declared: { package: '@acme/plugfiler', capabilities: ['files'] } });
    if (filer.kind !== 'plugin') throw new Error('plugfiler loaded as an adapter');
    const fileStore = watched();
    const host = createEmbeddedHost({
      modules: [
        { plugin: await pdf(), package: PDF },
        { plugin: filer, package: '@acme/plugfiler' },
      ],
      fileStore,
      moduleHost: () => ({ log: SILENT }),
    });
    const program =
      'import { `@lf/pdf` as pdf, `@acme/plugfiler` as filer } from plugins\n\nfunction render(run: <manual-[:Invocations]->>) {\n  doc = pdf.render("Quarterly update", { name: "update" })\n  kept = filer.copy(doc)\n  if (kept != "copy-update.pdf") { fail("copy answered ${kept}") }\n}\n\nlisten to manual-[:Invocations]-> fire render\n';
    expect(await saved(host, 'acme', program)).toEqual([]);
    const [ran] = await host.run('acme', { program: 'render' });
    expect(errorOf(ran?.outcome)).toBe('');
    expect(ran?.outcome).toMatchObject({ ok: true });
    expect(fileStore.stored.map((file) => file.name)).toEqual(['update.pdf', 'copy-update.pdf']);
    expect(fileStore.stored[1]?.bytes.equals(fileStore.stored[0]?.bytes ?? Buffer.alloc(0))).toBe(true);
  });

  it('keeps no state for a plugin: one that keeps state declares a credential, and this host refuses that', async () => {
    const definition = await loadModuleBytes(bytesOf('packages/module-kit/__test__/fixtures/plugkeeper/plugkeeper.wasm'), { name: 'plugkeeper', shown: 'plugkeeper.wasm', declared: { package: '@acme/plugkeeper', capabilities: ['state', 'files'] } });
    if (definition.kind !== 'plugin') throw new Error('plugkeeper loaded as an adapter');
    expect(definition.statePackage).toBe('@acme/plugkeeper');
    expect(() => createEmbeddedHost({ modules: [{ plugin: definition, package: '@acme/plugkeeper' }], fileStore: memoryFileStore() })).toThrow(
      '@acme/plugkeeper declares a credential, and this host runs plugin modules that declare none',
    );
  });

  describe('a plugin that answers files', () => {
    const twoFiles = (overrides: Partial<PluginModuleDefinition> = {}): PluginModuleDefinition => ({
      kind: 'plugin',
      name: '@acme/two',
      credentials: [],
      plugins: [
        {
          priced: false,
          signature: {
            name: 'render',
            description: 'Two files.',
            params: [{ name: 'text', type: { kind: 'string' }, required: true }],
            dataDependency: 'none',
            additions: {},
            effects: {},
            output: { kind: 'value', type: { kind: 'string' } },
          },
        },
      ],
      create: () => ({
        invokePlugin: async () => ({
          files: {
            first: { name: 'first.txt', base64: Buffer.from('one').toString('base64') },
            second: { name: 'second.txt', base64: Buffer.from('two').toString('base64') },
          },
        }),
      }),
      ...overrides,
    });
    const PROGRAM = 'import { `@acme/two` as two } from plugins\n\nfunction go(run: <manual-[:Invocations]->>) {\n  two.render("x")\n}\n\nlisten to manual-[:Invocations]-> fire go\n';

    it('takes back the files it stored when the store refuses a later one', async () => {
      const inner = memoryFileStore();
      const putOk: FileRef[] = [];
      const removed: FileRef[] = [];
      let puts = 0;
      const fileStore: ModuleFileStore = {
        store: async (input) => {
          puts += 1;
          if (puts === 2) {
            for await (const chunk of input.body) void chunk;
            throw new Error('the store is full');
          }
          const file = await inner.store(input);
          putOk.push(file);
          return file;
        },
        read: (input) => inner.read(input),
        remove: async (input) => {
          removed.push(input.file);
          return inner.remove(input);
        },
      };
      const host = createEmbeddedHost({ modules: [{ plugin: twoFiles(), package: '@acme/two' }], fileStore, moduleHost: () => ({ log: SILENT }) });
      expect(await saved(host, 'acme', PROGRAM)).toEqual([]);
      const [ran] = await host.run('acme', { program: 'render' });
      expect(errorOf(ran?.outcome)).toContain('the store is full');
      expect(puts).toBe(2);
      expect(removed).toEqual(putOk);
      expect(putOk).toHaveLength(1);
      await expect(fileStore.read({ tenant: 'acme', file: putOk[0]! })).rejects.toThrow('no stored document');
    });

    it('is refused when the host is made without a file store, if it declares it moves files', () => {
      expect(() => createEmbeddedHost({ modules: [{ plugin: twoFiles({ movesFiles: true }), package: '@acme/two' }] })).toThrow('@acme/two declares files, and this host was given no file store (fileStore)');
    });
  });

  describe('a call is judged as a function call is', () => {
    const CONVERT = (argument: string) =>
      `import { \`@acme/plugger\` as plugger } from plugins\n\nfunction go(run: <manual-[:Invocations]->>) {\n  total = plugger.convert(${argument})\n}\n\nlisten to manual-[:Invocations]-> fire go\n`;

    it('refuses an argument of the wrong type', async () => {
      const host = createEmbeddedHost({ modules: [{ plugin: await plugger(), package: '@acme/plugger' }] });
      const problems = await saved(host, 'acme', CONVERT('5'));
      expect(problems).toEqual([expect.stringContaining('input')]);
    });

    it('refuses a record input with a member it does not have', async () => {
      const host = createEmbeddedHost({ modules: [{ plugin: await plugger(), package: '@acme/plugger' }] });
      const problems = await saved(host, 'acme', CONVERT('{ amount: 1, base: "usd", extra: 2 }'));
      expect(problems).toEqual([expect.stringContaining('extra')]);
    });

    it('accepts a record input that leaves its optional member out', async () => {
      const host = createEmbeddedHost({ modules: [{ plugin: await plugger(), package: '@acme/plugger' }] });
      expect(await saved(host, 'acme', CONVERT('{ amount: 1, base: "usd" }'))).toEqual([]);
    });
  });
});
