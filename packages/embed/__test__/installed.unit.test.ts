// The Node reader of `lf.lock` and `lf-modules/`, held to the cases both hosts
// run (engine-contracts conformance/module-lock.json) and to Node's own texts.

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, closeSync, constants, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import * as fsPromises from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, relative } from 'node:path';

import { PROTOCOL_MINOR } from 'engine-contracts';
import * as componentHost from 'module-kit/component_host';

import { loadInstalledModules } from '..';
import { verifyInstalled, verifyProject, type ModuleVerdict } from '../installed';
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
          'ocr=@lf/gcp-document-ai 0.13.0 runs as a Node process (runs: node, npm package @listen-fire/document-ai). @listen-fire/embed does not start Node modules. (MODULE_KIND_NOT_INSTALLABLE)',
      },
    });
    await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toMatchObject({ code: 'MODULE_KIND_NOT_INSTALLABLE' });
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
    expect(airtable?.module.name).toBe('airtable');
    expect(airtable?.module.manifest.adapterType).toBe('airtable');
  });

  it('a module is loaded from the bytes that were checked', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadComponentBytes');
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
    const fromBytes = jest.spyOn(componentHost, 'loadComponentBytes');
    await loadInstalledModules(join(airtableProject({ reachesAnyHost: 'The vendor serves files from hosts it does not name.' }), 'lf-modules'));
    expect(fromBytes.mock.calls[0]?.[1]).toMatchObject({ reaches: AIRTABLE_REACHES, reachesAnyHost: true });
  });

  it("a module whose manifest names its address field is loaded with it, and its definition says it", async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadComponentBytes');
    const [airtable] = await loadInstalledModules(join(airtableProject({ addressField: 'baseUrl' }), 'lf-modules'));
    expect(fromBytes.mock.calls[0]?.[1]).toMatchObject({ addressField: 'baseUrl' });
    expect(airtable?.module.addressField).toBe('baseUrl');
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
      const fromBytes = jest.spyOn(componentHost, 'loadComponentBytes');
      const dir = project({ lock: withEntry({ manifest }), manifest });
      await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toMatchObject({ code: 'MODULE_KIND_NOT_INSTALLABLE' });
      expect(fromBytes).not.toHaveBeenCalled();
      fromBytes.mockRestore();
    }
  });

  it('a ready module that fills a role refuses the load before any component loads, while verifying it is ready', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadComponentBytes');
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
    await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toMatchObject({
      code: 'MODULE_ROLE_NOT_SUPPORTED',
      message: 'limiter=@lf/postgres fills the limiter role. This release of @listen-fire/embed cannot run a module that fills a role yet. (MODULE_ROLE_NOT_SUPPORTED)',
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

  it('one changed byte refuses the load and loads nothing', async () => {
    const fromBytes = jest.spyOn(componentHost, 'loadComponentBytes');
    const dir = airtableProject({ also: '@lf/notes', changed: '@lf/notes' });
    await expect(loadInstalledModules(join(dir, 'lf-modules'))).rejects.toMatchObject({ code: 'MODULE_CHECKSUM_MISMATCH' });
    expect(fromBytes).not.toHaveBeenCalled();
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
