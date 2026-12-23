// A component that moves files, in the embedded host: the host is given the store the files are
// kept in, as it is given where module state is kept. The filekeeper fixture stores the bytes its
// write's `Text` names (`put:abc`) through the call's files handle.

import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

import { loadComponentModule } from 'module-kit/component_host';
import { adapterInProcess, DEFAULT_FILE_LIMITS, noCredential, noFileStoreRefusal, refusingFiles, refusingKv } from 'module-kit';
import type { ModuleFileStore, ModuleLog } from 'module-kit';

import { createEmbeddedHost, memoryFileStore } from '..';

jest.setTimeout(180_000);

const REPO = path.resolve(__dirname, '../../..');
const PACKAGE = '@lf/filekeeper';
const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const PROGRAM = `import { \`${PACKAGE}\` as filer } from adapters
import { key } from credentials

keeper = connect filer using key

function put(run: <manual-[:Invocations]->>) {
  write keeper-[:Notes]-> { Text: "put:abc" }
}

listen to manual-[:Invocations]-> fire put
`;

async function filekeeper(log: ModuleLog = SILENT) {
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(REPO, 'packages/module-kit/__test__/fixtures/filekeeper/build.mjs')]);
  return loadComponentModule(stdout.trim(), { declared: { package: PACKAGE, capabilities: ['files'] }, log, callDeadlineMs: 20_000 });
}

/** A store that says what was put in it, as the tenant it was put for. */
function watched(): ModuleFileStore & { stored: Array<{ tenant: string; name: string; text: string }> } {
  const inner = memoryFileStore();
  const stored: Array<{ tenant: string; name: string; text: string }> = [];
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
      stored.push({ tenant: input.tenant, name: input.name, text: Buffer.concat(parts).toString('utf8') });
      return file;
    },
    read: (input) => inner.read(input),
    remove: (input) => inner.remove(input),
  };
}

describe('a component that moves files, in the embedded host', () => {
  it('refuses a module that moves files when no store is given', async () => {
    const module = await filekeeper();
    expect(() => createEmbeddedHost({ modules: [{ module, package: PACKAGE }] })).toThrow(`${PACKAGE} declares files, and this host was given no file store (fileStore)`);
  });

  it("refuses with the kit's own text, the same string for the same module", async () => {
    const module = await filekeeper();
    const embedded = (() => {
      try {
        createEmbeddedHost({ modules: [{ module, package: PACKAGE }] });
      } catch (error) {
        return error instanceof Error ? error.message : String(error);
      }
      return undefined;
    })();
    const kits = (() => {
      try {
        adapterInProcess(module, { tenant: 'acme', credential: noCredential('none'), log: SILENT, files: refusingFiles('none'), kv: refusingKv('none'), validateResults: false });
      } catch (error) {
        return error instanceof Error ? error.message : String(error);
      }
      return undefined;
    })();
    expect(embedded).toBe(noFileStoreRefusal(PACKAGE));
    expect(kits).toBe(noFileStoreRefusal(PACKAGE));
  });

  describe('a fileLimits the kit would refuse is refused when the host is made', () => {
    const KNOWN = Object.keys(DEFAULT_FILE_LIMITS).join(', ');
    it.each([
      ['negative', { fileBytes: -1 }, 'fileLimits.fileBytes must be a whole number above zero; this is -1'],
      ['zero', { filesPerCall: 0 }, 'fileLimits.filesPerCall must be a whole number above zero; this is 0'],
      ['a fraction', { streamsPerCall: 1.5 }, 'fileLimits.streamsPerCall must be a whole number above zero; this is 1.5'],
      ['a string', { nameBytes: '5' }, 'fileLimits.nameBytes must be a whole number above zero; this is 5'],
      ['an unknown key', { fileByts: 1 }, `fileLimits has no limit named "fileByts"; the limits are ${KNOWN}`],
      ['null', null, 'fileLimits must be an object of limits; this is null'],
      ['a list', [1], 'fileLimits must be an object of limits; this is a list'],
    ])('%s', (_what, fileLimits, text) => {
      // @ts-expect-error the wrong kind, as an untyped caller would pass it
      expect(() => createEmbeddedHost({ modules: [], fileLimits })).toThrow(text);
    });

    it('left out, or empty, the host is made and the defaults stand', () => {
      expect(() => createEmbeddedHost({ modules: [] })).not.toThrow();
      expect(() => createEmbeddedHost({ modules: [], fileLimits: {} })).not.toThrow();
      expect(() => createEmbeddedHost({ modules: [], fileLimits: { fileBytes: 7 } })).not.toThrow();
    });
  });

  it("lends the store to a connection's calls in a run", async () => {
    const module = await filekeeper();
    const fileStore = watched();
    const host = createEmbeddedHost({ modules: [{ module, package: PACKAGE }], fileStore, moduleHost: () => ({ log: SILENT }) });
    await host.connect('acme', { name: 'key', module, credential: { token: 'fake' } });
    const saved = await host.save('acme', { name: 'put', source: PROGRAM });
    expect(saved.saved ? [] : saved.problems).toEqual([]);
    const [ran, ...more] = await host.run('acme', { program: 'put' });
    expect(more).toEqual([]);
    expect(ran?.outcome).toMatchObject({ ok: true });
    expect(fileStore.stored).toEqual([{ tenant: 'acme', name: 'made.txt', text: 'abc' }]);
  });

  it('takes the limits it is given', async () => {
    const lines: string[] = [];
    const keep = (line: string) => void lines.push(line);
    const module = await filekeeper({ debug: keep, info: keep, warn: keep, error: keep });
    const fileStore = watched();
    const host = createEmbeddedHost({ modules: [{ module, package: PACKAGE }], fileStore, fileLimits: { fileBytes: 2 }, moduleHost: () => ({ log: SILENT }) });
    await host.connect('acme', { name: 'key', module, credential: { token: 'fake' } });
    await host.save('acme', { name: 'put', source: PROGRAM });
    await host.run('acme', { program: 'put' });
    expect(lines).toContain('filekeeper put=err:the file "made.txt" is over the limit of 2 bytes');
    expect(fileStore.stored).toEqual([]);
  });
});
