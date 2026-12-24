// The Node reader of `lf.lock` and `lf-modules/`, held to the cases both hosts
// run (engine-contracts conformance/module-lock.json) and to Node's own texts.

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, closeSync, constants, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import * as fsPromises from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { runInNewContext } from 'node:vm';
import { dirname, join, relative } from 'node:path';

import { PROTOCOL_MINOR } from 'engine-contracts';
import * as componentHost from 'module-kit/component_host';
import * as roleHost from 'module-kit/component_role_host';

import { InstalledModuleRefused, loadInstalledModules, type PackagedModule, type PackagedPlugin, type PackagedRole, type RoleChoice } from '..';
import { loadVerifiedModules, lockEntryText, verifyInstalled, verifyLockEntry, verifyProject, type ModuleVerdict } from '../installed';
import { byteOrder, isInstallable, parseJson, parseModuleName, sameJson, shown, writtenName } from '../installed_lock';

// Node's own fs/promises cannot be spied on in place, so reads pass through a
// mock that only counts them.
jest.mock('node:fs/promises', () => {
  const actual = jest.requireActual<typeof import('node:fs/promises')>('node:fs/promises');
  return { ...actual, readFile: jest.fn(actual.readFile) };
});

type CaseFile = { text: string } | { base64: string } | { json: unknown };

interface ModuleLockCase {
  case: string;
  files?: Record<string, CaseFile>;
  folders?: string[];
  links?: Record<string, string>;
  expect: { lock: string; naming?: string } | { modules: Record<string, string>; reaches?: Record<string, string[]>; reachesAnyHost?: Record<string, string | null>; capabilities?: Record<string, string[]> };
}

interface ModuleLockCases {
  shown: { input: string; output: string }[];
  names: { input: string; reads: { role: string | null; name: string } | null; installable?: boolean }[];
  cases: ModuleLockCase[];
}

const CASES: ModuleLockCases = JSON.parse(readFileSync(join(__dirname, '../../engine-contracts/conformance/module-lock.json'), 'utf8'));

// The Node kind's cases live beside the Rust tool's tests until they join the shared file; this reader is held to the same ones.
const NODE_CASES: ModuleLockCases = JSON.parse(readFileSync(join(__dirname, '../../../crates/lf/testdata/node_lock_cases.json'), 'utf8'));

const made: string[] = [];
afterEach(() => jest.restoreAllMocks());
afterAll(() => {
  for (const dir of made) rmSync(dir, { recursive: true, force: true });
});

function freshFolder(prefix = 'lf-embed-installed-'): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  made.push(dir);
  return dir;
}

function caseBytes(file: CaseFile): Buffer {
  if ('text' in file) return Buffer.from(file.text, 'utf8');
  if ('base64' in file) return Buffer.from(file.base64, 'base64');
  return Buffer.from(JSON.stringify(file.json, null, 2), 'utf8');
}

function writeCase(shared: ModuleLockCase): string {
  const dir = freshFolder();
  for (const [path, file] of Object.entries(shared.files ?? {})) {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), caseBytes(file));
  }
  for (const path of shared.folders ?? []) mkdirSync(join(dir, path), { recursive: true });
  for (const [path, target] of Object.entries(shared.links ?? {})) {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    symlinkSync(join(dir, target), join(dir, path));
  }
  return dir;
}

function verdictName(verdict: ModuleVerdict): string {
  return 'ready' in verdict ? 'ready' : verdict.refused.code;
}

describe('the shared lock cases', () => {
  it('no two cases share a name', () => {
    const names = CASES.cases.map((shared) => shared.case);
    expect(names.filter((name, at) => names.indexOf(name) !== at)).toEqual([]);
  });

  it.each(CASES.cases)('$case', runSharedCase);

  it.each(NODE_CASES.cases)('node: $case', runSharedCase);

  async function runSharedCase(shared: ModuleLockCase) {
    const dir = writeCase(shared);
    const expected = shared.expect;
    if ('lock' in expected) {
      const refusal = await verifyProject(dir).then(
        () => undefined,
        (error: unknown) => error,
      );
      expect(refusal).toMatchObject({ code: expected.lock });
      if (expected.naming !== undefined) expect(refusal).toHaveProperty('message', expect.stringContaining(expected.naming));
      return;
    }
    const verdicts = await verifyProject(dir);
    expect([...verdicts.keys()]).toEqual(Object.keys(expected.modules).sort(byteOrder));
    expect(Object.fromEntries([...verdicts].map(([name, verdict]) => [name, verdictName(verdict)]))).toEqual(expected.modules);
    if (expected.reaches !== undefined) {
      const reaches = Object.fromEntries([...verdicts].flatMap(([name, verdict]) => ('ready' in verdict ? [[name, [...verdict.ready.reaches]]] : [])));
      expect(reaches).toEqual(expected.reaches);
    }
    if (expected.reachesAnyHost !== undefined) {
      const reachesAnyHost = Object.fromEntries([...verdicts].flatMap(([name, verdict]) => ('ready' in verdict ? [[name, verdict.ready.reachesAnyHost]] : [])));
      expect(reachesAnyHost).toEqual(expected.reachesAnyHost);
    }
    if (expected.capabilities !== undefined) {
      const capabilities = Object.fromEntries([...verdicts].flatMap(([name, verdict]) => ('ready' in verdict ? [[name, [...verdict.ready.capabilities]]] : [])));
      expect(capabilities).toEqual(expected.capabilities);
    }
  }

  it.each(CASES.shown)('shown $input', ({ input, output }) => {
    expect(shown(input)).toBe(output);
  });

  it.each(CASES.names)('name $input', ({ input, reads, installable }) => {
    const parsed = parseModuleName(input);
    if (reads === null) {
      expect(parsed).toBeUndefined();
      return;
    }
    if (parsed === undefined) throw new Error(`${input} was refused`);
    expect(parsed.role ?? null).toBe(reads.role);
    expect(writtenName({ ...parsed, role: undefined })).toBe(reads.name);
    expect(writtenName(parsed)).toBe(input);
    expect(isInstallable(parsed)).toBe(installable);
  });
});

const HELLO = Buffer.from('\0asm hello', 'utf8');
const sha256 = (bytes: Uint8Array) => `sha256:${createHash('sha256').update(bytes).digest('hex')}`;
const HELLO_MANIFEST = { name: '@lf/hello', protocol: 2, runs: 'component', version: '0.1.0' };
const HELLO_ENTRY = {
  checksum: sha256(HELLO),
  digest: `sha256:${'a'.repeat(64)}`,
  manifest: HELLO_MANIFEST,
  range: '0.1',
  source: 'ghcr.io/listen-fire/modules/hello',
  version: '0.1.0',
};
const READY_LOCK = { lockVersion: 1, modules: { '@lf/hello': HELLO_ENTRY } };

function project(options: { lock?: unknown; without?: 'lf.lock'; manifest?: unknown; wasm?: Uint8Array } = {}): string {
  const dir = freshFolder();
  if (options.without !== 'lf.lock') writeFileSync(join(dir, 'lf.lock'), JSON.stringify(options.lock ?? READY_LOCK, null, 2));
  const folder = join(dir, 'lf-modules/@lf/hello');
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(options.manifest ?? HELLO_MANIFEST, null, 2));
  writeFileSync(join(folder, 'module.wasm'), options.wasm ?? HELLO);
  return dir;
}

function withEntry(entry: Record<string, unknown>): unknown {
  return { lockVersion: 1, modules: { '@lf/hello': { ...HELLO_ENTRY, ...entry } } };
}

async function refusalOf(dir: string): Promise<unknown> {
  const verdict = (await verifyInstalled(join(dir, 'lf-modules'))).get('@lf/hello');
  return verdict !== undefined && 'refused' in verdict ? verdict.refused : verdict;
}

describe('verifyInstalled', () => {
  it('the project folder is refused, naming the folder to pass', async () => {
    const dir = project();
    await expect(verifyInstalled(dir)).rejects.toMatchObject({
      code: 'MODULES_FOLDER_INVALID',
      message: `${dir} is not an lf-modules folder. Pass the lf-modules folder that listen-fire install wrote, such as ./lf-modules. (MODULES_FOLDER_INVALID)`,
    });
  });

  it('a relative folder is shown as the absolute folder it was read from', async () => {
    const folder = join(project({ without: 'lf.lock' }), 'lf-modules');
    await expect(verifyInstalled(relative(process.cwd(), folder))).rejects.toThrow(`there is no lf.lock beside ${folder}.`);
  });

  it('lf-modules copied without lf.lock says to copy lf.lock beside it', async () => {
    const folder = join(project({ without: 'lf.lock' }), 'lf-modules');
    await expect(verifyInstalled(folder)).rejects.toMatchObject({
      code: 'LOCK_MISSING',
      message: `there is no lf.lock beside ${folder}. Copy lf.lock with lf-modules, or run listen-fire install where lf.lock is. (LOCK_MISSING)`,
    });
  });

  it('a lock from a newer listen-fire says to upgrade @listen-fire/embed', async () => {
    const newer = project({ lock: { lockVersion: 3, modules: {} } });
    await expect(verifyInstalled(join(newer, 'lf-modules'))).rejects.toMatchObject({
      code: 'LOCK_FORMAT_UNKNOWN',
      message: 'lf.lock is lock format 3, which @listen-fire/embed cannot read (it reads formats 1 and 2). Upgrade @listen-fire/embed. (LOCK_FORMAT_UNKNOWN)',
    });
    const signed = project({ lock: { ...READY_LOCK, modules: { '@lf/hello': { ...HELLO_ENTRY, signature: 'x' } } } });
    await expect(verifyInstalled(join(signed, 'lf-modules'))).rejects.toMatchObject({
      code: 'LOCK_FIELD_UNKNOWN',
      message:
        'lf.lock has a field @listen-fire/embed does not know: modules.@lf/hello.signature. A newer listen-fire wrote it. Upgrade @listen-fire/embed, then load the modules again. (LOCK_FIELD_UNKNOWN)',
    });
  });

  it('a lock that cannot be read says to restore it, then load the modules again', async () => {
    const latin = project();
    writeFileSync(join(latin, 'lf.lock'), Buffer.from([0x7b, 0xff, 0x7d]));
    await expect(verifyInstalled(join(latin, 'lf-modules'))).rejects.toMatchObject({
      code: 'LOCK_UNREADABLE',
      message: 'lf.lock cannot be read: it is not UTF-8 text. Restore it from version control, then load the modules again. (LOCK_UNREADABLE)',
    });
    const linked = project({ without: 'lf.lock' });
    writeFileSync(join(linked, 'real.lock'), JSON.stringify(READY_LOCK));
    symlinkSync(join(linked, 'real.lock'), join(linked, 'lf.lock'));
    await expect(verifyInstalled(join(linked, 'lf-modules'))).rejects.toMatchObject({
      code: 'LOCK_UNREADABLE',
      message:
        'lf.lock cannot be read: it is a link, and @listen-fire/embed reads lf.lock only as a real file. Restore it from version control, then load the modules again. (LOCK_UNREADABLE)',
    });
  });

  it('a link under lf-modules is refused by its path', async () => {
    const dir = project();
    const wasm = join(dir, 'lf-modules/@lf/hello/module.wasm');
    rmSync(wasm);
    writeFileSync(join(dir, 'elsewhere.wasm'), HELLO);
    symlinkSync(join(dir, 'elsewhere.wasm'), wasm);
    expect(await refusalOf(dir)).toMatchObject({
      code: 'MODULE_FOLDER_LINKED',
      message: `${wasm} is a link. @listen-fire/embed reads modules only in real folders under lf-modules/. Remove the link, then run listen-fire install. (MODULE_FOLDER_LINKED)`,
    });
  });

  it('a remote or mcp module is a kind this release cannot load', async () => {
    const remote = { ...HELLO_MANIFEST, runs: 'remote', url: 'https://hello.example.com' };
    expect(await refusalOf(project({ lock: withEntry({ manifest: remote }), manifest: remote }))).toMatchObject({
      code: 'MODULE_KIND_NOT_INSTALLABLE',
      message:
        '@lf/hello 0.1.0 runs on a remote server (runs: remote). This release of @listen-fire/embed cannot load that kind of module yet. (MODULE_KIND_NOT_INSTALLABLE)',
    });
    const mcp = { name: '@lf/hello', runs: 'mcp', url: 'https://hello.example.com', version: '0.1.0' };
    expect(await refusalOf(project({ lock: withEntry({ manifest: mcp }), manifest: mcp }))).toMatchObject({
      code: 'MODULE_KIND_NOT_INSTALLABLE',
      message:
        '@lf/hello 0.1.0 is settings for an MCP server (runs: mcp). This release of @listen-fire/embed cannot load that kind of module yet. (MODULE_KIND_NOT_INSTALLABLE)',
    });
  });

  it('a Node module from the lock is refused by name, naming its npm package', async () => {
    const dir = freshFolder();
    const entry = {
      listed: true,
      node: { engines: '>=24.20.0 <25', integrity: `sha512-${Buffer.alloc(64, 3).toString('base64')}`, package: '@listen-fire/document-ai', start: 'lf-external.yaml' },
      range: '0.13',
      version: '0.13.0',
    };
    writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 2, modules: { 'ocr=@lf/gcp-document-ai': entry } }));
    // No lf-modules folder at all: a Node entry is refused before any folder is looked at.
    const verdict = (await verifyProject(dir)).get('ocr=@lf/gcp-document-ai');
    expect(verdict).toMatchObject({
      refused: {
        code: 'MODULE_KIND_NOT_INSTALLABLE',
        message:
          'ocr=@lf/gcp-document-ai 0.13.0 runs as a Node process (runs: node, npm package @listen-fire/document-ai). @listen-fire/embed does not start a Node module that fills a role. (MODULE_KIND_NOT_INSTALLABLE)',
      },
    });
    await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toMatchObject({ code: 'MODULE_KIND_NOT_INSTALLABLE' });
  });

  it('a Node adapter from the lock is not ready by its kind, saying what starts it, and loadInstalledModules checks its folder as that start does', async () => {
    const dir = freshFolder();
    const entry = {
      listed: true,
      node: { engines: '>=24.20.0 <25', integrity: `sha512-${Buffer.alloc(64, 3).toString('base64')}`, package: '@acme/crm-module', start: 'lf-external.yaml' },
      range: '1',
      version: '1.0.0',
    };
    writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 2, modules: { '@acme/crm': entry } }));
    expect((await verifyProject(dir)).get('@acme/crm')).toMatchObject({
      refused: {
        code: 'MODULE_KIND_NOT_INSTALLABLE',
        message:
          '@acme/crm 1.0.0 runs as a Node process (runs: node, npm package @acme/crm-module). loadInstalledModules loads only components. Start it with startInstalledNodeModule. (MODULE_KIND_NOT_INSTALLABLE)',
      },
    });
    // No lf-modules folder: the start's first check of the folder refuses it.
    await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toMatchObject({ code: 'NODE_MODULE_NOT_INSTALLED_HERE' });
  });

  it('a protocol this package does not speak names the remedy for its direction', async () => {
    const newer = { ...HELLO_MANIFEST, protocolMinor: 1000 };
    expect(await refusalOf(project({ lock: withEntry({ manifest: newer }), manifest: newer }))).toMatchObject({
      code: 'MODULE_PROTOCOL_UNSPOKEN',
      message: `@lf/hello 0.1.0 needs adapter protocol 2.1000. @listen-fire/embed speaks 2.0 to 2.${PROTOCOL_MINOR}. Upgrade @listen-fire/embed, or add an earlier version of @lf/hello. (MODULE_PROTOCOL_UNSPOKEN)`,
    });
    const older = { ...HELLO_MANIFEST, protocol: 1 };
    expect(await refusalOf(project({ lock: withEntry({ manifest: older }), manifest: older }))).toMatchObject({
      code: 'MODULE_PROTOCOL_UNSPOKEN',
      message: `@lf/hello 0.1.0 needs adapter protocol 1.0. @listen-fire/embed speaks 2.0 to 2.${PROTOCOL_MINOR}. Add a later version of @lf/hello. (MODULE_PROTOCOL_UNSPOKEN)`,
    });
  });

  it('a changed module.wasm shows both checksums by their first 12 characters', async () => {
    const changed = Buffer.from('\0asm hellO', 'utf8');
    expect(await refusalOf(project({ wasm: changed }))).toMatchObject({
      code: 'MODULE_CHECKSUM_MISMATCH',
      message: `lf-modules/@lf/hello/module.wasm is not the file lf.lock pins (lf.lock: ${sha256(HELLO).slice(0, 19)}, the file: ${sha256(changed).slice(0, 19)}). Run listen-fire install to fetch it again. (MODULE_CHECKSUM_MISMATCH)`,
    });
  });

  it('a module that cannot be read gives the system error', async () => {
    const dir = project();
    const wasm = join(dir, 'lf-modules/@lf/hello/module.wasm');
    chmodSync(wasm, 0);
    expect(await refusalOf(dir)).toMatchObject({
      code: 'MODULE_NOT_READABLE',
      message: `${wasm} cannot be read: EACCES: permission denied. (MODULE_NOT_READABLE)`,
    });
  });

  it('a folder at lf-module.json is refused without being read', async () => {
    const dir = project();
    const manifest = join(dir, 'lf-modules/@lf/hello/lf-module.json');
    rmSync(manifest);
    mkdirSync(manifest);
    expect(await refusalOf(dir)).toMatchObject({
      code: 'MODULE_NOT_READABLE',
      message: `${manifest} cannot be read: it is not a regular file. (MODULE_NOT_READABLE)`,
    });
  });

  it('an lf-module.json 10,000 arrays deep does not match the lock, and exhausts no stack', async () => {
    const deep = { ...HELLO_MANIFEST, zq: 1 };
    const dir = project({ lock: withEntry({ manifest: deep }) });
    writeFileSync(join(dir, 'lf-modules/@lf/hello/lf-module.json'), `{"name": "@lf/hello", "protocol": 2, "runs": "component", "version": "0.1.0", "zq": ${'['.repeat(10_000)}${']'.repeat(10_000)}}`);
    expect(await refusalOf(dir)).toMatchObject({ code: 'MODULE_MANIFEST_MISMATCH' });
  });

  it('a ready module carries the bytes that were hashed, read once', async () => {
    const dir = project();
    const reads = jest.mocked(fsPromises.readFile);
    const verdict = (await verifyInstalled(join(dir, 'lf-modules'))).get('@lf/hello');
    expect(verdict).toEqual({ ready: { name: '@lf/hello', version: HELLO_ENTRY.version, reaches: [], reachesAnyHost: null, addressField: null, capabilities: [], bytes: new Uint8Array(HELLO) } });
    expect(reads.mock.calls.filter(([path]) => path === join(dir, 'lf-modules/@lf/hello/module.wasm'))).toHaveLength(1);
  });

  it('verdicts come in byte order of names, whatever order the lock holds them in', async () => {
    const names = ['@lf/zz', '@lf/a-b', '@lf/a', '@lf/a0'];
    const dir = project({ lock: { lockVersion: 1, modules: Object.fromEntries(names.map((name) => [name, lockedModule(name, HELLO).entry])) } });
    for (const name of names) lockedModule(name, HELLO).write(dir);
    expect([...(await verifyInstalled(join(dir, 'lf-modules'))).keys()]).toEqual(['@lf/a', '@lf/a-b', '@lf/a0', '@lf/zz']);
  });

  it("the caller's folder is escaped in a message", async () => {
    const folder = join(freshFolder('lf-embed-a\u202eb-'), 'lf-modules');
    mkdirSync(folder);
    await expect(verifyInstalled(folder)).rejects.toThrow(`there is no lf.lock beside ${folder.replace('\u202e', '\\u{202e}')}.`);
  });

  it('text from the lock is escaped', async () => {
    const odd = project({ lock: { ...READY_LOCK, modules: { '@lf/hello': { ...HELLO_ENTRY, 'a‮b': 1 } } } });
    await expect(verifyInstalled(join(odd, 'lf-modules'))).rejects.toThrow('modules.@lf/hello.a\\u{202e}b');
  });

  it('numbers keep the text they were written as', () => {
    expect(sameJson(parseJson('{"x": 2.0}'), parseJson('{"x": 2}'))).toBe(false);
    expect(sameJson(parseJson('{"x": 2}'), parseJson('{"x": 2}'))).toBe(true);
  });
});

/** The adapter module of a loaded entry; a plugin entry is a failure of the test. */
function adapterOf(entry: PackagedModule | PackagedPlugin | PackagedRole | undefined): PackagedModule['module'] {
  if (entry === undefined || !('module' in entry)) throw new Error('expected a loaded adapter module');
  return entry.module;
}

const AIRTABLE_WASM = readFileSync(join(__dirname, '../../../modules/airtable/dist/airtable.wasm'));
const AIRTABLE_CHECKSUM = sha256(AIRTABLE_WASM);
const AIRTABLE_REACHES = ['api.airtable.com'];

function lockedModule(name: string, wasm: Uint8Array, options: { written?: Uint8Array; reachesAnyHost?: string; addressField?: string } = {}) {
  const { written = wasm, reachesAnyHost, addressField } = options;
  const manifest = { name, protocol: 2, runs: 'component', version: '0.1.0', ...(reachesAnyHost === undefined ? {} : { reachesAnyHost }), ...(addressField === undefined ? {} : { addressField }) };
  return {
    entry: {
      checksum: sha256(wasm),
      digest: `sha256:${'a'.repeat(64)}`,
      manifest: name === '@lf/airtable' ? { ...manifest, reaches: AIRTABLE_REACHES } : manifest,
      range: '0.1',
      source: `ghcr.io/listen-fire/modules/${name.slice(4)}`,
      version: '0.1.0',
    },
    write(dir: string) {
      const folder = join(dir, 'lf-modules', name);
      mkdirSync(folder, { recursive: true });
      writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(this.entry.manifest, null, 2));
      writeFileSync(join(folder, 'module.wasm'), written);
    },
  };
}

// `changed` is a module whose file on disk differs by one byte from the one the lock pins.
function airtableProject(options: { also?: string; changed?: string; reachesAnyHost?: string; addressField?: string } = {}): string {
  const dir = freshFolder();
  const flipped = Buffer.from(AIRTABLE_WASM);
  flipped[flipped.length - 1] = (flipped[flipped.length - 1] ?? 0) ^ 1;
  const wanted = ['@lf/airtable', ...(options.also !== undefined ? [options.also] : [])];
  const modules = wanted.map((name) => lockedModule(name, AIRTABLE_WASM, { written: name === options.changed ? flipped : AIRTABLE_WASM, ...(options.reachesAnyHost === undefined ? {} : { reachesAnyHost: options.reachesAnyHost }), ...(options.addressField === undefined ? {} : { addressField: options.addressField }) }));
  writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 1, modules: Object.fromEntries(modules.map((m) => [m.entry.manifest.name, m.entry])) }, null, 2));
  for (const module of modules) module.write(dir);
  return dir;
}

describe('loadInstalledModules', () => {
  it('the installed Airtable is named as programs connect it', async () => {
    const [airtable, ...more] = await loadInstalledModules(join(airtableProject(), 'lf-modules'));
    expect(more).toEqual([]);
    expect(airtable?.package).toBe('@lf/airtable');
    const module = airtable !== undefined && 'module' in airtable ? airtable.module : undefined;
    expect(module?.name).toBe('airtable');
    expect(module?.manifest.adapterType).toBe('airtable');
  });

  it('a lock of adapters answers adapters only, and a plugin module answers a plugin beside them', async () => {
    const dir = freshFolder();
    const pdf = readFileSync(join(__dirname, '../../../modules/pdf/dist/pdf.wasm'));
    const modules = [lockedModule('@lf/airtable', AIRTABLE_WASM), lockedModule('@lf/pdf', pdf)];
    writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 1, modules: Object.fromEntries(modules.map((m) => [m.entry.manifest.name, m.entry])) }, null, 2));
    for (const module of modules) module.write(dir);
    const [airtable, plugin, ...more] = await loadInstalledModules(join(dir, 'lf-modules'));
    expect(more).toEqual([]);
    expect(airtable && 'module' in airtable).toBe(true);
    expect(plugin && 'plugin' in plugin ? [plugin.package, plugin.plugin.kind, plugin.plugin.package] : undefined).toEqual(['@lf/pdf', 'plugin', '@lf/pdf']);
  });

  it('a module is loaded from the bytes that were checked', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    const fromPath = jest.spyOn(componentHost, 'loadComponentModule');
    await loadInstalledModules(join(airtableProject(), 'lf-modules'));
    expect(fromBytes).toHaveBeenCalledTimes(1);
    expect(sha256(fromBytes.mock.calls[0]?.[0] ?? new Uint8Array())).toBe(AIRTABLE_CHECKSUM);
    expect(fromBytes.mock.calls[0]?.[1]).toEqual({
      name: 'airtable',
      shown: 'lf-modules/@lf/airtable/module.wasm',
      reaches: AIRTABLE_REACHES,
      reachesAnyHost: false,
      declared: { package: '@lf/airtable', capabilities: [] },
    });
    expect(fromPath).not.toHaveBeenCalled();
  });

  it('a module whose manifest says why it reaches any host is loaded for any host', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    await loadInstalledModules(join(airtableProject({ reachesAnyHost: 'The vendor serves files from hosts it does not name.' }), 'lf-modules'));
    expect(fromBytes.mock.calls[0]?.[1]).toMatchObject({ reaches: AIRTABLE_REACHES, reachesAnyHost: true });
  });

  it("a module whose manifest names its address field is loaded with it, and its definition says it", async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    const [airtable] = await loadInstalledModules(join(airtableProject({ addressField: 'baseUrl' }), 'lf-modules'));
    expect(fromBytes.mock.calls[0]?.[1]).toMatchObject({ addressField: 'baseUrl' });
    expect(airtable !== undefined && 'module' in airtable ? airtable.module.addressField : undefined).toBe('baseUrl');
  });

  it.each([
    ['access_token', 'the manifest\'s addressField must name a credential field of the module\'s own, not "access_token", which listen-fire reads'],
    ['LF_x', 'the manifest\'s addressField must name a credential field of the module\'s own, not "LF_x", which listen-fire reads'],
    ['base url', "the manifest's addressField must be the name of one of the module's credential fields: letters, digits and _"],
  ])('a manifest whose address field is %s is refused by name', async (addressField, why) => {
    await expect(loadInstalledModules(join(airtableProject({ addressField }), 'lf-modules'))).rejects.toThrow(why);
  });

  it('a remote or mcp module refuses the load and loads nothing', async () => {
    const remote = { ...HELLO_MANIFEST, runs: 'remote', url: 'https://hello.example.com' };
    const mcp = { name: '@lf/hello', runs: 'mcp', url: 'https://hello.example.com', version: '0.1.0' };
    for (const manifest of [remote, mcp]) {
      const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
      const dir = project({ lock: withEntry({ manifest }), manifest });
      await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toMatchObject({ code: 'MODULE_KIND_NOT_INSTALLABLE' });
      expect(fromBytes).not.toHaveBeenCalled();
      fromBytes.mockRestore();
    }
  });

  it('a limiter module that no role names is verified ready and not loaded; naming its role is refused before any component loads', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    const manifest = { ...HELLO_MANIFEST, name: '@lf/postgres', role: 'limiter' };
    const written = 'limiter=@lf/postgres';
    const dir = freshFolder();
    writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 2, modules: { [written]: { ...HELLO_ENTRY, manifest } } }, null, 2));
    const folder = join(dir, 'lf-modules', 'limiter=@lf', 'postgres');
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(manifest, null, 2));
    writeFileSync(join(folder, 'module.wasm'), HELLO);
    const verdicts = await verifyInstalled(join(dir, 'lf-modules'));
    const verdict = verdicts.get(written);
    expect(verdict === undefined ? 'missing' : verdictName(verdict)).toBe('ready');
    expect(await loadInstalledModules(join(dir, 'lf-modules'))).toEqual([]);
    // A product written in JavaScript can name a role the types leave out.
    const roles: Record<string, RoleChoice> = { limiter: { module: '@lf/postgres' } };
    await expect(loadInstalledModules(join(dir, 'lf-modules'), { roles })).rejects.toMatchObject({
      code: 'MODULE_ROLE_NOT_SUPPORTED',
      message:
        'roles.limiter: @listen-fire/embed runs installed modules of the models, judge, files and ocr roles; give the limiter part to createEmbeddedHost as an object of your own. (MODULE_ROLE_NOT_SUPPORTED)',
    });
    expect(fromBytes).not.toHaveBeenCalled();
  });

  it('a manifest that fills a role and names an address field is refused by name, as listen-fire refuses it', async () => {
    const manifest = { ...HELLO_MANIFEST, name: '@lf/postgres', role: 'limiter', addressField: 'baseUrl' };
    const dir = freshFolder();
    writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 2, modules: { 'limiter=@lf/postgres': { ...HELLO_ENTRY, manifest } } }, null, 2));
    const folder = join(dir, 'lf-modules', 'limiter=@lf', 'postgres');
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(manifest, null, 2));
    writeFileSync(join(folder, 'module.wasm'), HELLO);
    await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toThrow(
      "the manifest's addressField names an adapter's credential field; a module that fills a role is lent the address given at listen-fire connect --base-url",
    );
  });

  describe('the modules that fill the models, judge, files and ocr roles', () => {
    const FIXTURES = join(__dirname, '../../module-kit/__test__/fixtures');
    const KEEPING = readFileSync(join(FIXTURES, 'role-echoes/files-keeping.wasm'));
    const MODELS_ECHO = readFileSync(join(FIXTURES, 'models-echo/models-echo.wasm'));
    const JUDGE_MODEL = readFileSync(join(__dirname, '../../../role-modules/judge-model/dist/judge-model.wasm'));

    /** A project whose lock holds each module, written `role=@scope/name`, with its file. */
    function rolesProject(modules: Array<{ written: string; wasm: Uint8Array; capabilities?: string[] }>): string {
      const dir = freshFolder();
      const entries = modules.map(({ written, wasm, capabilities }) => {
        const [role, name] = written.split('=');
        const manifest = { name, protocol: 2, runs: 'component', version: '0.1.0', role, ...(capabilities !== undefined ? { capabilities } : {}) };
        const [scope, bare] = (name ?? '').split('/');
        const folder = join(dir, 'lf-modules', `${role}=${scope}`, bare ?? '');
        mkdirSync(folder, { recursive: true });
        writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(manifest, null, 2));
        writeFileSync(join(folder, 'module.wasm'), wasm);
        return [written, { ...HELLO_ENTRY, checksum: sha256(wasm), manifest }] as const;
      });
      writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 2, modules: Object.fromEntries(entries) }, null, 2));
      return dir;
    }

    it('a role module that no role names fills nothing and is not loaded, as listen-fire runs only the module lf.yaml names', async () => {
      const fromRole = jest.spyOn(roleHost, 'loadRoleBytes');
      const dir = rolesProject([
        { written: 'judge=@lf/model', wasm: JUDGE_MODEL, capabilities: ['models'] },
        { written: 'models=@acme/echo', wasm: MODELS_ECHO },
      ]);
      expect(await loadInstalledModules(join(dir, 'lf-modules'))).toEqual([]);
      expect(fromRole).not.toHaveBeenCalled();
    });

    it('of two installed modules of one role, the one roles names loads and the other is not loaded', async () => {
      const fromRole = jest.spyOn(roleHost, 'loadRoleBytes');
      const dir = rolesProject([
        { written: 'models=@lf/anthropic', wasm: MODELS_ECHO },
        { written: 'models=@lf/openai', wasm: MODELS_ECHO },
      ]);
      const loaded = await loadInstalledModules(join(dir, 'lf-modules'), { roles: { models: { module: '@lf/openai' } } });
      expect(loaded.map((each) => ('role' in each ? each.package : 'other'))).toEqual(['models=@lf/openai']);
      expect(fromRole.mock.calls.map(([, loading]) => loading.declared?.package)).toEqual(['models=@lf/openai']);
    });

    it('a role module loads as the part it fills, named under its role, with the settings it is given', async () => {
      const dir = rolesProject([{ written: 'files=@acme/keeping', wasm: KEEPING }]);
      const [files, ...more] = await loadInstalledModules(join(dir, 'lf-modules'), { roles: { files: { module: '@acme/keeping', settings: { bucket: 'b' } } } });
      expect(more).toEqual([]);
      expect(files !== undefined && 'role' in files ? [files.role, files.package] : undefined).toEqual(['files', 'files=@acme/keeping']);
      if (files === undefined || !('role' in files) || files.role !== 'files') throw new Error('not a files role');
      const kept = await files.fileStore.store({ tenant: 'acme', name: 'a.txt', contentType: 'text/plain', body: (async function* () { yield Buffer.from('hi'); })() });
      const chunks: Uint8Array[] = [];
      for await (const chunk of await files.fileStore.read({ tenant: 'acme', file: kept })) chunks.push(chunk);
      expect(Buffer.concat(chunks).toString()).toBe('hi');
    });

    it('a named module that is not installed, or is installed in another role, is refused in the words listen-fire uses', async () => {
      const fromRole = jest.spyOn(roleHost, 'loadRoleBytes');
      const dir = rolesProject([{ written: 'files=@acme/keeping', wasm: KEEPING }]);
      await expect(loadInstalledModules(join(dir, 'lf-modules'), { roles: { files: { module: '@acme/kept' } } })).rejects.toMatchObject({
        code: 'MODULE_NOT_INSTALLED',
        message: 'roles.files.module: "@acme/kept" is not installed as files=@acme/kept. To install it: listen-fire add files=@acme/kept, then listen-fire connect files=@acme/kept (MODULE_NOT_INSTALLED)',
      });
      await expect(loadInstalledModules(join(dir, 'lf-modules'), { roles: { ocr: { module: '@acme/keeping' } } })).rejects.toMatchObject({
        code: 'MODULE_NOT_INSTALLED',
        message: 'roles.ocr.module: "@acme/keeping" is not installed as ocr=@acme/keeping. To install it: listen-fire add ocr=@acme/keeping, then listen-fire connect ocr=@acme/keeping (MODULE_NOT_INSTALLED)',
      });
      expect(fromRole).not.toHaveBeenCalled();
    });

    it('a module named with its role written in is refused in the words listen-fire uses', async () => {
      const dir = rolesProject([{ written: 'files=@acme/keeping', wasm: KEEPING }]);
      await expect(loadInstalledModules(join(dir, 'lf-modules'), { roles: { files: { module: 'files=@acme/keeping' } } })).rejects.toMatchObject({
        code: 'MODULE_NAME_INVALID',
        message: 'roles.files.module: write "@acme/keeping": the key gives the role. (MODULE_NAME_INVALID)',
      });
    });

    it('a role entry of the wrong shape is refused saying what a role entry is, before anything loads', async () => {
      const fromRole = jest.spyOn(roleHost, 'loadRoleBytes');
      const dir = rolesProject([{ written: 'models=@lf/anthropic', wasm: MODELS_ECHO }]);
      // JSON.parse answers untyped, as a JavaScript caller's object is: TypeScript refuses these shapes.
      await expect(loadInstalledModules(join(dir, 'lf-modules'), { roles: JSON.parse('{ "models=@lf/anthropic": { "settings": { "a": "b" } } }') })).rejects.toMatchObject({
        code: 'MODULE_NAME_INVALID',
        message: 'roles["models=@lf/anthropic"]: a role entry is keyed by its role alone and names its module: roles: { models: { module: "@lf/anthropic" } }. (MODULE_NAME_INVALID)',
      });
      await expect(loadInstalledModules(join(dir, 'lf-modules'), { roles: JSON.parse('{ "models": { "settings": { "a": "b" } } }') })).rejects.toMatchObject({
        code: 'MODULE_NAME_INVALID',
        message: 'roles.models.module is required: a role entry names its module, as roles: { models: { module: "@lf/anthropic" } }. (MODULE_NAME_INVALID)',
      });
      await expect(loadInstalledModules(join(dir, 'lf-modules'), { roles: JSON.parse('{ "models": "@lf/anthropic" }') })).rejects.toMatchObject({
        code: 'MODULE_NAME_INVALID',
        message: 'roles.models.module is required: a role entry names its module, as roles: { models: { module: "@lf/anthropic" } }. (MODULE_NAME_INVALID)',
      });
      expect(fromRole).not.toHaveBeenCalled();
    });

    it('a judge that declares models with no models role named is refused in the words listen-fire uses', async () => {
      const dir = rolesProject([
        { written: 'judge=@lf/model', wasm: JUDGE_MODEL, capabilities: ['models'] },
        { written: 'models=@acme/echo', wasm: MODELS_ECHO },
      ]);
      await expect(loadInstalledModules(join(dir, 'lf-modules'), { roles: { judge: { module: '@lf/model' } } })).rejects.toMatchObject({
        code: 'MODELS_ROLE_EMPTY',
        message:
          'the judge module judge=@lf/model asks a model, and nothing fills the models role: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" } (MODELS_ROLE_EMPTY)',
      });
    });

    it('a judge that declares models is lent the installed models role', async () => {
      const dir = rolesProject([
        { written: 'judge=@lf/model', wasm: JUDGE_MODEL, capabilities: ['models'] },
        { written: 'models=@acme/echo', wasm: MODELS_ECHO },
      ]);
      const fromRole = jest.spyOn(roleHost, 'loadRoleBytes');
      const loaded = await loadInstalledModules(join(dir, 'lf-modules'), { roles: { judge: { module: '@lf/model' }, models: { module: '@acme/echo' } } });
      expect(loaded.map((each) => ('role' in each ? each.role : 'other'))).toEqual(['judge', 'models']);
      const judgeLoad = fromRole.mock.calls.find(([, loading]) => loading.role === 'judge')?.[1];
      expect(typeof judgeLoad?.models).toBe('function');
      expect(fromRole.mock.calls.map(([, loading]) => loading.role)).toEqual(['models', 'judge']);
    });

    it('a named models role beside moduleHost.models is refused; an installed one no role names is not', async () => {
      const dir = rolesProject([{ written: 'models=@acme/echo', wasm: MODELS_ECHO }]);
      const models = async () => ({ text: '', cost: [] });
      await expect(loadInstalledModules(join(dir, 'lf-modules'), { moduleHost: { models }, roles: { models: { module: '@acme/echo' } } })).rejects.toThrow(
        'models=@acme/echo fills the models role (roles.models) and moduleHost.models was given: both would lend the models role to the modules that declare models. Pass one of them.',
      );
      expect(await loadInstalledModules(join(dir, 'lf-modules'), { moduleHost: { models } })).toEqual([]);
    });
  });

  it('one changed byte refuses the load and loads nothing', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    const dir = airtableProject({ also: '@lf/notes', changed: '@lf/notes' });
    await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toMatchObject({ code: 'MODULE_CHECKSUM_MISMATCH' });
    expect(fromBytes).not.toHaveBeenCalled();
  });
});

describe('verifyLockEntry', () => {
  const HELLO_TEXT = JSON.stringify(HELLO_ENTRY);
  const ENTRY_VERDICTS = ['ready', 'MODULE_KIND_NOT_INSTALLABLE', 'MODULE_CHECKSUM_MISMATCH', 'MODULE_PROTOCOL_UNSPOKEN'];

  async function agreeWithFolder(shared: ModuleLockCase) {
    if (!('modules' in shared.expect)) return;
    const dir = writeCase(shared);
    const folderVerdicts = await verifyProject(dir);
    const lockText = readFileSync(join(dir, 'lf.lock'), 'utf8');
    for (const [name, verdict] of folderVerdicts) {
      if (!ENTRY_VERDICTS.includes(verdictName(verdict))) continue;
      const wasm = join(dir, 'lf-modules', name, 'module.wasm');
      const bytes = (() => {
        try {
          return new Uint8Array(readFileSync(wasm));
        } catch {
          return new Uint8Array();
        }
      })();
      const answer = verifyLockEntry({ name, entry: lockEntryText(lockText, name), bytes });
      expect(verdictName(answer)).toBe(verdictName(verdict));
    }
  }

  it.each(CASES.cases)('agrees with verifyProject: $case', agreeWithFolder);
  it.each(NODE_CASES.cases)('agrees with verifyProject, node: $case', agreeWithFolder);

  it('answers ready with the facts the folder path answers', () => {
    expect(verifyLockEntry({ name: '@lf/hello', entry: HELLO_TEXT, bytes: new Uint8Array(HELLO) })).toMatchObject({
      ready: { name: '@lf/hello', version: '0.1.0', reaches: [], capabilities: [], bytes: new Uint8Array(HELLO) },
    });
  });

  it('refuses other bytes by name', () => {
    const changed = Buffer.from(HELLO);
    changed[changed.length - 1] = (changed[changed.length - 1] ?? 0) ^ 1;
    const verdict = verifyLockEntry({ name: '@lf/hello', entry: HELLO_TEXT, bytes: changed });
    expect(verdict).toMatchObject({
      refused: {
        code: 'MODULE_CHECKSUM_MISMATCH',
        message: `the bytes given for @lf/hello are not the file its lock entry pins (the entry: ${sha256(HELLO).slice(0, 19)}, the bytes: ${sha256(changed).slice(0, 19)}). Install the module again. (MODULE_CHECKSUM_MISMATCH)`,
      },
    });
  });

  it('refuses an entry that is not JSON', () => {
    const verdict = verifyLockEntry({ name: '@lf/hello', entry: '{', bytes: HELLO });
    expect(verdict).toMatchObject({ refused: { code: 'LOCK_UNREADABLE' } });
    expect('refused' in verdict && verdict.refused.message).toMatch(/^the lock entry given for @lf\/hello cannot be read: it is not JSON \(/);
  });

  it('refuses a field it does not know', () => {
    const verdict = verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify({ ...HELLO_ENTRY, extra: 1 }), bytes: HELLO });
    expect(verdict).toMatchObject({
      refused: {
        code: 'LOCK_FIELD_UNKNOWN',
        message: 'the lock entry given for @lf/hello has a field @listen-fire/embed does not know: modules.@lf/hello.extra. A newer listen-fire wrote it. Upgrade @listen-fire/embed. (LOCK_FIELD_UNKNOWN)',
      },
    });
  });

  it("an entry's protocol minor is read by its digits", () => {
    const entry = HELLO_TEXT.replace('"protocol":2', '"protocol":2,"protocolMinor":9007199254740993');
    expect(entry).toContain('9007199254740993');
    const verdict = verifyLockEntry({ name: '@lf/hello', entry, bytes: HELLO });
    // A minor rounded to 9007199254740992 is refused too, so only the digits in the text tell the two apart.
    expect(verdict).toMatchObject({ refused: { code: 'MODULE_PROTOCOL_UNSPOKEN' } });
    expect('refused' in verdict && verdict.refused.message).toContain('needs adapter protocol 2.9007199254740993. ');
  });

  it('loadVerifiedModules loads what verifyLockEntry answered', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    const verdict = verifyLockEntry({ name: '@lf/airtable', entry: JSON.stringify(lockedModule('@lf/airtable', AIRTABLE_WASM).entry), bytes: AIRTABLE_WASM });
    if (!('ready' in verdict)) throw new Error('not ready');
    const [airtable] = await loadVerifiedModules([verdict.ready]);
    expect(airtable?.package).toBe('@lf/airtable');
    expect(sha256(fromBytes.mock.calls[0]?.[0] ?? new Uint8Array())).toBe(AIRTABLE_CHECKSUM);
    expect(fromBytes.mock.calls[0]?.[1]).toMatchObject({ shown: '@lf/airtable' });
  });
});

describe('verifyLockEntry holds its own copy of the bytes', () => {
  const AIRTABLE_TEXT = JSON.stringify(lockedModule('@lf/airtable', AIRTABLE_WASM).entry);

  function ready(bytes: Uint8Array) {
    const verdict = verifyLockEntry({ name: '@lf/airtable', entry: AIRTABLE_TEXT, bytes });
    if (!('ready' in verdict)) throw new Error(`not ready: ${verdict.refused.message}`);
    return verdict.ready;
  }

  it('bytes the caller changes after the check are not what loads', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    const callers = new Uint8Array(AIRTABLE_WASM);
    const verdict = ready(callers);
    callers.fill(0);
    const [airtable] = await loadVerifiedModules([verdict]);
    expect(adapterOf(airtable).manifest.adapterType).toBe('airtable');
    expect(sha256(fromBytes.mock.calls[0]?.[0] ?? new Uint8Array())).toBe(AIRTABLE_CHECKSUM);
  });

  it('bytes the caller changes while the load runs are not what loads either', async () => {
    const callers = new Uint8Array(AIRTABLE_WASM);
    const verdict = ready(callers);
    const loading = loadVerifiedModules([verdict]);
    callers.fill(0);
    const [airtable] = await loading;
    expect(adapterOf(airtable).manifest.adapterType).toBe('airtable');
  });

  it('the bytes the verdict gives out are a copy: changing them changes nothing that loads', async () => {
    const verdict = ready(new Uint8Array(AIRTABLE_WASM));
    verdict.bytes.fill(0);
    expect(sha256(verdict.bytes)).toBe(AIRTABLE_CHECKSUM);
    const [airtable] = await loadVerifiedModules([verdict]);
    expect(adapterOf(airtable).manifest.adapterType).toBe('airtable');
  });

  it('the verdict cannot be written through its type, and its lists are frozen', () => {
    const verdict = ready(new Uint8Array(AIRTABLE_WASM));
    // @ts-expect-error bytes is read only
    const write = () => (verdict.bytes = new Uint8Array());
    expect(write).toThrow(TypeError);
    expect(() => (verdict.reaches as string[]).push('evil.example.com')).toThrow(TypeError);
    expect(verdict.reaches).toEqual(AIRTABLE_REACHES);
  });

  it('a view at an offset into a larger buffer is hashed as the view, not the whole buffer', () => {
    const whole = new Uint8Array(HELLO.length + 12);
    whole.set(HELLO, 5);
    const view = whole.subarray(5, 5 + HELLO.length);
    const verdict = verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify(HELLO_ENTRY), bytes: view });
    expect(verdict).toMatchObject({ ready: { name: '@lf/hello' } });
    expect('ready' in verdict && verdict.ready.bytes).toEqual(new Uint8Array(HELLO));
    expect(verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify(HELLO_ENTRY), bytes: whole })).toMatchObject({ refused: { code: 'MODULE_CHECKSUM_MISMATCH' } });
  });

  it('empty bytes are refused by the checksum text', () => {
    const verdict = verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify(HELLO_ENTRY), bytes: new Uint8Array() });
    expect(verdict).toMatchObject({
      refused: {
        code: 'MODULE_CHECKSUM_MISMATCH',
        message: `the bytes given for @lf/hello are not the file its lock entry pins (the entry: ${sha256(HELLO).slice(0, 19)}, the bytes: ${sha256(new Uint8Array()).slice(0, 19)}). Install the module again. (MODULE_CHECKSUM_MISMATCH)`,
      },
    });
  });

  it.each([
    ['a string', 'hello'],
    ['undefined', undefined],
    ['a plain array', [0, 1]],
    ['null', null],
    ['a DataView', new DataView(new ArrayBuffer(4))],
    ['a Float32Array', new Float32Array(4)],
    ['a Uint16Array', new Uint16Array(4)],
    ['a Uint8ClampedArray', new Uint8ClampedArray(4)],
    ['an ArrayBuffer', new ArrayBuffer(4)],
  ])('%s passed as bytes is refused by the name of the argument', (_what, bytes) => {
    // @ts-expect-error the wrong type, as an untyped caller would pass it
    expect(() => verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify(HELLO_ENTRY), bytes })).toThrow(
      new TypeError('verifyLockEntry needs "bytes" to be a Uint8Array (or a Buffer), the module\'s file'),
    );
  });

  it('bytes from another realm are bytes: a Uint8Array made in a vm context is checked, not refused as the wrong kind', () => {
    const bytes: unknown = runInNewContext('new Uint8Array([1, 2, 3])');
    expect(bytes instanceof Uint8Array).toBe(false);
    // @ts-expect-error a value of another realm, which the type cannot name
    const verdict = verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify(HELLO_ENTRY), bytes });
    expect('refused' in verdict && verdict.refused.message).toMatch(/are not the file its lock entry pins/);
  });

  it('a verdict that verifyLockEntry or verifyInstalled did not make is refused by loadVerifiedModules, naming the element and the module', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    const made = ready(new Uint8Array(AIRTABLE_WASM));
    const forged = { ...made, bytes: new Uint8Array(AIRTABLE_WASM) };
    const text = (element: string) => `loadVerifiedModules loads only modules that verifyLockEntry or verifyInstalled answered ready: ${element} was not (a copy or a spread of a verdict is not the verdict)`;
    await expect(loadVerifiedModules([forged])).rejects.toThrow(new TypeError(text('element 0 (@lf/airtable)')));
    await expect(loadVerifiedModules([made, forged])).rejects.toThrow(new TypeError(text('element 1 (@lf/airtable)')));
    await expect(loadVerifiedModules([made, { ...forged, name: undefined } as never])).rejects.toThrow(new TypeError(text('element 1')));
    await expect(loadVerifiedModules([null as never])).rejects.toThrow(new TypeError(text('element 0')));
    expect(fromBytes).not.toHaveBeenCalled();
  });

  it('a refusal handed to the loader is refused as a verdict no check answered ready', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
    const verdict = verifyLockEntry({ name: '@lf/airtable', entry: AIRTABLE_TEXT, bytes: new Uint8Array(4) });
    if (!('refused' in verdict)) throw new Error('was not refused');
    await expect(loadVerifiedModules([verdict as never])).rejects.toThrow(/answered ready: element 0 was not/);
    await expect(loadVerifiedModules([verdict.refused as never])).rejects.toThrow(TypeError);
    expect(fromBytes).not.toHaveBeenCalled();
  });

  it('a structuredClone of a verdict is not the verdict', async () => {
    const made = ready(new Uint8Array(AIRTABLE_WASM));
    await expect(loadVerifiedModules([structuredClone(made)])).rejects.toThrow(/element 0 \(@lf\/airtable\) was not/);
  });

  it('the same verdict loaded twice loads twice, each from its own copy of the checked bytes', async () => {
    const verdict = ready(new Uint8Array(AIRTABLE_WASM));
    const first = await loadVerifiedModules([verdict]);
    const second = await loadVerifiedModules([verdict]);
    expect(adapterOf(first[0]).manifest.adapterType).toBe('airtable');
    expect(adapterOf(second[0]).manifest.adapterType).toBe('airtable');
  });

  it('the bytes are copied once for an entry that is accepted, and not at all for one refused before the checksum', () => {
    const copied = jest.spyOn(Uint8Array.prototype, 'slice');
    const remote = { ...HELLO_ENTRY, manifest: { name: '@lf/hello', runs: 'remote', url: 'https://hello.example.com', protocol: 2, version: '0.1.0' } };
    expect(verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify(remote), bytes: HELLO })).toMatchObject({ refused: { code: 'MODULE_KIND_NOT_INSTALLABLE' } });
    expect(verifyLockEntry({ name: '@lf/hello', entry: '{', bytes: HELLO })).toMatchObject({ refused: { code: 'LOCK_UNREADABLE' } });
    expect(copied).not.toHaveBeenCalled();
    expect(verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify(HELLO_ENTRY), bytes: HELLO })).toHaveProperty('ready');
    expect(copied).toHaveBeenCalledTimes(1);
  });
});

// Every refusal the bytes path can give, one case each. A host that holds
// bytes has no lf.lock and no lf-modules/ folder, so no text may name either.
describe('the texts of the bytes path name neither lf.lock nor lf-modules/', () => {
  const MANIFEST_OF = (more: Record<string, unknown>) => ({ ...HELLO_MANIFEST, ...more });
  const withManifest = (more: Record<string, unknown>) => ({ ...HELLO_ENTRY, manifest: MANIFEST_OF(more) });
  const NODE_ENTRY = { integrity: `sha512-${Buffer.alloc(64, 1).toString('base64')}`, package: '@lf/hello', start: 'hello.yaml', engines: '>=24' };
  const nodeEntry = (more: Record<string, unknown> = {}) => ({ listed: true, node: NODE_ENTRY, range: '0.1', version: '0.1.0', ...more });
  const REMOTE = { name: '@lf/hello', runs: 'remote', url: 'https://hello.example.com', protocol: 2, version: '0.1.0' };
  const ROLE_NAME = 'limiter=@lf/hello';

  // [label, name, entry, code]
  const cases: [string, string, unknown, string][] = [
    ['entry is not JSON', '@lf/hello', '{', 'LOCK_UNREADABLE'],
    ['entry is not a module name', 'hello', HELLO_ENTRY, 'LOCK_UNREADABLE'],
    ['entry is under @builtin/', '@builtin/hello', HELLO_ENTRY, 'LOCK_UNREADABLE'],
    ['entry is not an object', '@lf/hello', [], 'LOCK_UNREADABLE'],
    ['entry has an unknown field', '@lf/hello', { ...HELLO_ENTRY, extra: 1 }, 'LOCK_FIELD_UNKNOWN'],
    ['entry has no version', '@lf/hello', { ...HELLO_ENTRY, version: undefined }, 'LOCK_UNREADABLE'],
    ['entry version is not text', '@lf/hello', { ...HELLO_ENTRY, version: 1 }, 'LOCK_UNREADABLE'],
    ['entry version is not a version', '@lf/hello', { ...HELLO_ENTRY, version: 'x' }, 'LOCK_UNREADABLE'],
    ['entry has no source', '@lf/hello', { ...HELLO_ENTRY, source: undefined }, 'LOCK_UNREADABLE'],
    ['entry source is not a registry address', '@lf/hello', { ...HELLO_ENTRY, source: 'x' }, 'LOCK_UNREADABLE'],
    ['entry digest is not a digest', '@lf/hello', { ...HELLO_ENTRY, digest: 'x' }, 'LOCK_UNREADABLE'],
    ['entry checksum is not text', '@lf/hello', { ...HELLO_ENTRY, checksum: 1 }, 'LOCK_UNREADABLE'],
    ['entry checksum is not a digest', '@lf/hello', { ...HELLO_ENTRY, checksum: 'x' }, 'LOCK_UNREADABLE'],
    ['entry listed is not true or false', '@lf/hello', { ...HELLO_ENTRY, listed: 'yes' }, 'LOCK_UNREADABLE'],
    ['entry has no range', '@lf/hello', { ...HELLO_ENTRY, range: undefined }, 'LOCK_UNREADABLE'],
    ['entry range is not a range', '@lf/hello', { ...HELLO_ENTRY, range: 'x' }, 'LOCK_UNREADABLE'],
    ['entry range does not hold its version', '@lf/hello', { ...HELLO_ENTRY, range: '9.9' }, 'LOCK_UNREADABLE'],
    ['entry has no manifest', '@lf/hello', { ...HELLO_ENTRY, manifest: undefined }, 'LOCK_UNREADABLE'],
    ['entry manifest is not an object', '@lf/hello', { ...HELLO_ENTRY, manifest: 1 }, 'LOCK_UNREADABLE'],
    ['entry component has no checksum', '@lf/hello', { ...HELLO_ENTRY, checksum: undefined }, 'LOCK_UNREADABLE'],
    ['manifest holds a number that is not whole', '@lf/hello', withManifest({ protocol: 2.5 }), 'LOCK_UNREADABLE'],
    ['manifest has no name', '@lf/hello', withManifest({ name: undefined }), 'LOCK_UNREADABLE'],
    ['manifest name is not text', '@lf/hello', withManifest({ name: 1 }), 'LOCK_UNREADABLE'],
    ['manifest name is not a module name', '@lf/hello', withManifest({ name: 'hello' }), 'LOCK_UNREADABLE'],
    ['manifest name is under @builtin/', '@lf/hello', withManifest({ name: '@builtin/hello' }), 'LOCK_UNREADABLE'],
    ['manifest role is not text', '@lf/hello', withManifest({ role: 1 }), 'LOCK_UNREADABLE'],
    ['manifest role is not a role', '@lf/hello', withManifest({ role: 'x' }), 'LOCK_UNREADABLE'],
    ['manifest runs is not known', '@lf/hello', withManifest({ runs: 'x' }), 'LOCK_UNREADABLE'],
    ['manifest of a remote module has no url', '@lf/hello', withManifest({ runs: 'remote', url: undefined }), 'LOCK_UNREADABLE'],
    ['manifest reaches is not a list', '@lf/hello', withManifest({ reaches: 'x' }), 'LOCK_UNREADABLE'],
    ['manifest reaches lists a non text', '@lf/hello', withManifest({ reaches: [1] }), 'LOCK_UNREADABLE'],
    ['manifest reaches lists a bad host', '@lf/hello', withManifest({ reaches: ['A B'] }), 'LOCK_UNREADABLE'],
    ['manifest reachesAnyHost is not a sentence', '@lf/hello', withManifest({ reachesAnyHost: '  ' }), 'LOCK_UNREADABLE'],
    ['manifest addressField is not a field name', '@lf/hello', withManifest({ addressField: 'base url' }), 'LOCK_UNREADABLE'],
    ['manifest addressField is one listen-fire reads', '@lf/hello', withManifest({ addressField: 'access_token' }), 'LOCK_UNREADABLE'],
    ['manifest capabilities is not a list', '@lf/hello', withManifest({ capabilities: 'x' }), 'LOCK_UNREADABLE'],
    ['manifest capabilities names an unknown one', '@lf/hello', withManifest({ capabilities: ['x'] }), 'LOCK_UNREADABLE'],
    ['manifest has no protocol', '@lf/hello', withManifest({ protocol: undefined }), 'LOCK_UNREADABLE'],
    ['manifest of a role module has an addressField', ROLE_NAME, withManifest({ name: '@lf/hello', role: 'limiter', addressField: 'baseUrl' }), 'LOCK_UNREADABLE'],
    ['manifest names another module than the entry', '@lf/hello', withManifest({ name: '@lf/other' }), 'LOCK_UNREADABLE'],
    ['manifest says another version than the entry', '@lf/hello', withManifest({ version: '0.2.0' }), 'LOCK_UNREADABLE'],
    ['node is not an object', '@lf/hello', nodeEntry({ node: 1 }), 'LOCK_UNREADABLE'],
    ['node has an unknown field', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, extra: 1 } }), 'LOCK_FIELD_UNKNOWN'],
    ['node has no package', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, package: undefined } }), 'LOCK_UNREADABLE'],
    ['node package is not text', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, package: 1 } }), 'LOCK_UNREADABLE'],
    ['node package is not a package name', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, package: 'A B' } }), 'LOCK_UNREADABLE'],
    ['node has a registry field too', '@lf/hello', nodeEntry({ source: 'ghcr.io/listen-fire/modules/hello' }), 'LOCK_UNREADABLE'],
    ['node is not listed', '@lf/hello', nodeEntry({ listed: false }), 'LOCK_UNREADABLE'],
    ['entry source is not text', '@lf/hello', { ...HELLO_ENTRY, source: 1 }, 'LOCK_UNREADABLE'],
    ['entry digest is not text', '@lf/hello', { ...HELLO_ENTRY, digest: 1 }, 'LOCK_UNREADABLE'],
    ['entry has no digest', '@lf/hello', { ...HELLO_ENTRY, digest: undefined }, 'LOCK_UNREADABLE'],
    ['entry range is not text', '@lf/hello', { ...HELLO_ENTRY, range: 1 }, 'LOCK_UNREADABLE'],
    ['manifest has no version', '@lf/hello', withManifest({ version: undefined }), 'LOCK_UNREADABLE'],
    ['manifest has no runs', '@lf/hello', withManifest({ runs: undefined }), 'LOCK_UNREADABLE'],
    ['manifest runs is not text', '@lf/hello', withManifest({ runs: 1 }), 'LOCK_UNREADABLE'],
    ['manifest url is not text', '@lf/hello', withManifest({ runs: 'remote', url: 1 }), 'LOCK_UNREADABLE'],
    ['manifest protocol is text', '@lf/hello', withManifest({ protocol: '2' }), 'LOCK_UNREADABLE'],
    ['manifest protocolMinor is text', '@lf/hello', withManifest({ protocolMinor: '0' }), 'LOCK_UNREADABLE'],
    ['node has no start', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, start: undefined } }), 'LOCK_UNREADABLE'],
    ['node start is not text', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, start: 1 } }), 'LOCK_UNREADABLE'],
    ['node has no integrity', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, integrity: undefined } }), 'LOCK_UNREADABLE'],
    ['node integrity is not an integrity', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, integrity: 'x' } }), 'LOCK_UNREADABLE'],
    ['node has no engines', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, engines: undefined } }), 'LOCK_UNREADABLE'],
    ['node engines is not text', '@lf/hello', nodeEntry({ node: { ...NODE_ENTRY, engines: 1 } }), 'LOCK_UNREADABLE'],
    ['kind: runs as a Node process', '@lf/hello', nodeEntry(), 'MODULE_KIND_NOT_INSTALLABLE'],
    ['kind: runs on a remote server', '@lf/hello', { ...HELLO_ENTRY, manifest: REMOTE }, 'MODULE_KIND_NOT_INSTALLABLE'],
    ['kind: is settings for an MCP server', '@lf/hello', { ...HELLO_ENTRY, manifest: { name: '@lf/hello', runs: 'mcp', url: 'https://hello.example.com', version: '0.1.0' } }, 'MODULE_KIND_NOT_INSTALLABLE'],
    ['protocol of an older major', '@lf/hello', withManifest({ protocol: 1 }), 'MODULE_PROTOCOL_UNSPOKEN'],
    ['protocol of a newer major', '@lf/hello', withManifest({ protocol: 3 }), 'MODULE_PROTOCOL_UNSPOKEN'],
    ['protocol of a newer minor', '@lf/hello', withManifest({ protocolMinor: PROTOCOL_MINOR + 1 }), 'MODULE_PROTOCOL_UNSPOKEN'],
    ['checksum: other bytes', '@lf/hello', HELLO_ENTRY, 'MODULE_CHECKSUM_MISMATCH'],
  ];

  // Every case but the last holds the bytes its entry pins, so the check that is under test is the one that refuses.
  const bytesOf = (code: string) => (code === 'MODULE_CHECKSUM_MISMATCH' ? Buffer.from('other bytes') : HELLO);

  it.each(cases)('%s', (_label, name, entry, code) => {
    const text = typeof entry === 'string' ? entry : JSON.stringify(entry);
    const verdict = verifyLockEntry({ name, entry: text, bytes: bytesOf(code) });
    if (!('refused' in verdict)) throw new Error(`${_label} was not refused`);
    expect(verdict.refused.code).toBe(code);
    expect(verdict.refused.message).not.toMatch(/lf\.lock|lf-modules/);
    expect(verdict.refused.message).toContain(name === 'hello' ? 'hello' : name);
  });

  it('every refusal is a different text, so no case went through another one', () => {
    const texts = cases.map(([, name, entry, code]) => {
      const verdict = verifyLockEntry({ name, entry: typeof entry === 'string' ? entry : JSON.stringify(entry), bytes: bytesOf(code) });
      return 'refused' in verdict ? verdict.refused.message.replace(/\(.*?\)/g, '') : 'ready';
    });
    expect(texts).not.toContain('ready');
    expect(new Set(texts).size).toBe(texts.length);
  });

  it('the kind is refused before the checksum, whatever the bytes', () => {
    expect(verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify({ ...HELLO_ENTRY, manifest: REMOTE }), bytes: HELLO })).toMatchObject({
      refused: {
        code: 'MODULE_KIND_NOT_INSTALLABLE',
        message: '@lf/hello 0.1.0 runs on a remote server (runs: remote). This release of @listen-fire/embed cannot load that kind of module yet. (MODULE_KIND_NOT_INSTALLABLE)',
      },
    });
  });

  it('the form words end by telling the host what to give, in terms a host that holds bytes has', () => {
    const verdict = verifyLockEntry({ name: '@lf/hello', entry: '{', bytes: HELLO });
    expect('refused' in verdict && verdict.refused.message).toMatch(/\. Give the entry as listen-fire install wrote it; lockEntryText gives it\. \(LOCK_UNREADABLE\)$/);
  });

  it('a module that fills a role refuses the load without naming a folder', async () => {
    const manifest = { ...HELLO_MANIFEST, role: 'limiter' };
    const verdict = verifyLockEntry({ name: ROLE_NAME, entry: JSON.stringify({ ...HELLO_ENTRY, manifest }), bytes: HELLO });
    if (!('ready' in verdict)) throw new Error('not ready');
    expect(await loadVerifiedModules([verdict.ready])).toEqual([]);
    const roles: Record<string, RoleChoice> = { limiter: { module: '@lf/hello' } };
    const error = await loadVerifiedModules([verdict.ready], { roles }).then(
      () => undefined,
      (refused: unknown) => refused,
    );
    expect(error).toMatchObject({ code: 'MODULE_ROLE_NOT_SUPPORTED' });
    expect(error instanceof Error && error.message).not.toMatch(/lf\.lock|lf-modules/);
  });

  it('bytes that are not a component refuse the load by the module name, not a folder', async () => {
    const verdict = verifyLockEntry({ name: '@lf/hello', entry: JSON.stringify(HELLO_ENTRY), bytes: HELLO });
    if (!('ready' in verdict)) throw new Error('not ready');
    const error = await loadVerifiedModules([verdict.ready]).then(
      () => undefined,
      (refused: unknown) => refused,
    );
    expect(error).toBeInstanceOf(Error);
    expect(error instanceof Error && error.message).toMatch(/^the WebAssembly module @lf\/hello could not be read as a component: /);
    expect(error instanceof Error && error.message).not.toMatch(/lf\.lock|lf-modules/);
  });
});

describe('the texts of the folder path are as they were', () => {
  it('a changed module.wasm', async () => {
    const changed = Buffer.from('\0asm hellO', 'utf8');
    expect(await refusalOf(project({ wasm: changed }))).toMatchObject({
      message: `lf-modules/@lf/hello/module.wasm is not the file lf.lock pins (lf.lock: ${sha256(HELLO).slice(0, 19)}, the file: ${sha256(changed).slice(0, 19)}). Run listen-fire install to fetch it again. (MODULE_CHECKSUM_MISMATCH)`,
    });
  });

  it('a module that is pinned and not installed, and a component that cannot be read', async () => {
    const dir = project();
    rmSync(join(dir, 'lf-modules/@lf/hello/module.wasm'));
    expect(await refusalOf(dir)).toMatchObject({
      message: '@lf/hello is pinned in lf.lock but is not in lf-modules/. Run listen-fire install to fetch it. (MODULE_NOT_INSTALLED)',
    });
    const loaded = project();
    await expect(loadInstalledModules(join(loaded, 'lf-modules'))).rejects.toThrow(/^the WebAssembly module lf-modules\/@lf\/hello\/module\.wasm could not be read as a component: /);
  });
});

describe('lockEntryText', () => {
  it('gives the entry the lock holds, with its digits, as text verifyLockEntry accepts', () => {
    const lockText = JSON.stringify({ lockVersion: 2, modules: { '@lf/hello': HELLO_ENTRY } }, null, 2);
    const text = lockEntryText(lockText, '@lf/hello');
    expect(JSON.parse(text)).toEqual(HELLO_ENTRY);
    expect(verifyLockEntry({ name: '@lf/hello', entry: text, bytes: HELLO })).toMatchObject({ ready: { name: '@lf/hello' } });
  });

  it('keeps a number past 2^53 as written', () => {
    const lockText = '{"lockVersion":2,"modules":{"@lf/x":{"n":9007199254740993,"m":[9007199254740993,1.50,1E3],"k":{"a":-0}}}}';
    expect(lockEntryText(lockText, '@lf/x')).toBe('{"n":9007199254740993,"m":[9007199254740993,1.50,1E3],"k":{"a":-0}}');
  });

  it('is read whatever the key order and white space, and a name found elsewhere in the text is not the entry', () => {
    const lockText = `{ "modules" : {\n "@lf/ab": {"x": 2},\n  "@lf/a": {"x": "@lf/ab", "y": {"@lf/a": 1}} }, "lockVersion" : 2 }`;
    expect(lockEntryText(lockText, '@lf/a')).toBe('{"x":"@lf/ab","y":{"@lf/a":1}}');
    expect(lockEntryText(lockText, '@lf/ab')).toBe('{"x":2}');
  });

  it('a name that is the start of another is not that entry', () => {
    const lockText = '{"lockVersion":2,"modules":{"@lf/hello-world":{"x":1}}}';
    expect(() => lockEntryText(lockText, '@lf/hello')).toThrow('lf.lock holds no entry for @lf/hello. Run listen-fire install to fetch it. (MODULE_NOT_INSTALLED)');
    expect(() => lockEntryText(lockText, '@lf/hello-world-2')).toThrow('lf.lock holds no entry for @lf/hello-world-2.');
  });

  it('reads the lock as the folder path does: a lock of another version is refused in the same words', async () => {
    const lockText = JSON.stringify({ lockVersion: 3, modules: { '@lf/hello': HELLO_ENTRY } });
    const message = 'lf.lock is lock format 3, which @listen-fire/embed cannot read (it reads formats 1 and 2). Upgrade @listen-fire/embed. (LOCK_FORMAT_UNKNOWN)';
    expect(() => lockEntryText(lockText, '@lf/hello')).toThrow(message);
    const dir = project({ lock: JSON.parse(lockText) });
    await expect(verifyInstalled(join(dir, 'lf-modules'))).rejects.toThrow(message);
  });

  it('reads the lock as the folder path does: a malformed lock is refused in the same words', async () => {
    const lockTexts = ['{"modules":{}}', '{"lockVersion":"2","modules":{}}', '{"lockVersion":2,"modules":[]}', '{"lockVersion":2,"modules":{},"extra":1}', '[]', 'null', '{'];
    for (const lockText of lockTexts) {
      const dir = freshFolder();
      mkdirSync(join(dir, 'lf-modules'));
      writeFileSync(join(dir, 'lf.lock'), lockText);
      const folderError = await verifyInstalled(join(dir, 'lf-modules')).then(
        () => undefined,
        (error: unknown) => error,
      );
      expect(folderError).toBeInstanceOf(InstalledModuleRefused);
      let entryError: unknown;
      try {
        lockEntryText(lockText, '@lf/hello');
      } catch (error) {
        entryError = error;
      }
      expect(entryError).toBeInstanceOf(InstalledModuleRefused);
      expect(entryError instanceof Error && entryError.message).toBe(folderError instanceof Error ? folderError.message : undefined);
    }
  });

  it('refuses a module the lock does not hold, by name', () => {
    const lockText = JSON.stringify(READY_LOCK);
    expect(() => lockEntryText(lockText, '@lf/other')).toThrow('lf.lock holds no entry for @lf/other. Run listen-fire install to fetch it. (MODULE_NOT_INSTALLED)');
  });

  it('refuses a lock that is not a lock', () => {
    expect(() => lockEntryText('{', '@lf/hello')).toThrow(/^lf\.lock cannot be read: it is not JSON \(/);
    expect(() => lockEntryText('{"lockVersion":2}', '@lf/hello')).toThrow('lf.lock cannot be read: it has no "modules" object.');
  });
});

// A FIFO cannot be written by the shared cases. Opening one for reading waits
// for a writer, so a reader that opened it would hang: the race fails the test
// instead, and opening the FIFO for writing then releases the stuck read.
const unixOnly = process.platform === 'win32' ? describe.skip : describe;
unixOnly('a path that is not a regular file', () => {
  async function withinLimit<T>(fifo: string, verdict: Promise<T>): Promise<T | 'hung'> {
    let timer: NodeJS.Timeout | undefined;
    const hung = new Promise<'hung'>((settle) => {
      timer = setTimeout(() => settle('hung'), 2000);
    });
    const first = await Promise.race([verdict, hung]);
    clearTimeout(timer);
    if (first === 'hung') closeSync(openSync(fifo, constants.O_WRONLY | constants.O_NONBLOCK));
    return first;
  }

  it('a FIFO at module.wasm is refused without being read', async () => {
    const dir = project();
    const wasm = join(dir, 'lf-modules/@lf/hello/module.wasm');
    rmSync(wasm);
    execFileSync('mkfifo', [wasm]);
    expect(await withinLimit(wasm, refusalOf(dir))).toMatchObject({
      code: 'MODULE_NOT_READABLE',
      message: `${wasm} cannot be read: it is not a regular file. (MODULE_NOT_READABLE)`,
    });
  });

  it('a FIFO at lf.lock is refused without being read', async () => {
    const dir = project({ without: 'lf.lock' });
    const lock = join(dir, 'lf.lock');
    execFileSync('mkfifo', [lock]);
    const refusal = verifyInstalled(join(dir, 'lf-modules')).then(
      () => undefined,
      (error: unknown) => error,
    );
    expect(await withinLimit(lock, refusal)).toMatchObject({
      code: 'LOCK_UNREADABLE',
      message: 'lf.lock cannot be read: it is not a regular file. Restore it from version control, then load the modules again. (LOCK_UNREADABLE)',
    });
  });
});
