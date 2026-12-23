// The modules `listen-fire install` placed in a project's `lf-modules/`,
// checked against `lf.lock` with no network (docs/contracts/module-lock.md,
// "How a host verifies, with no network"). A link is never followed: every
// path is looked at with `lstat` before it is read, and a link that points at
// nothing is still a link. The same look refuses a file that is not a regular
// file and a folder that is not a folder: opening a FIFO or a device would
// wait forever or read without end. Each file is read once, so the bytes
// hashed are the bytes a loader would load.

import { createHash } from 'node:crypto';
import { lstat, readFile } from 'node:fs/promises';
import type { Stats } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';

import { MANIFEST_PROTOCOL_VERSION, PROTOCOL_MINOR, type WireCoreSlotShape } from 'engine-contracts';
import { loadComponentBytes, type ModuleHostLending } from 'module-kit/component_host';

import type { PackagedModule } from '.';

import {
  InstalledModuleRefused,
  NotJson,
  errorCode,
  lockUnreadable,
  moduleFolder,
  parseJson,
  readLock,
  sameJson,
  shown,
  unreachable,
  utf8Text,
  type InstalledRefusalCode,
  type JsonValue,
  type LockedModule,
} from './installed_lock';

export { InstalledModuleRefused, type InstalledRefusalCode };

export interface VerifiedModule {
  /** The written form: `role=@scope/name` for a module that fills a role. */
  name: string;
  role: WireCoreSlotShape | undefined;
  version: string;
  reaches: readonly string[];
  /** Its manifest's sentence of why it may reach any host, or null. */
  reachesAnyHost: string | null;
  /** Its manifest's address field (`addressField`), or null. */
  addressField: string | null;
  /** What its lock manifest declares it is lent (`"capabilities"`). */
  capabilities: readonly string[];
  bytes: Uint8Array;
}

export type ModuleVerdict = { ready: VerifiedModule } | { refused: InstalledModuleRefused };

const MODULES_FOLDER = 'lf-modules';

/** Every lock entry checked, in byte order of names: the folder first, then the protocol. Throws for a refusal of the folder or the whole lock. */
export async function verifyInstalled(folder: string): Promise<Map<string, ModuleVerdict>> {
  const absolute = resolve(folder);
  if (basename(absolute) !== MODULES_FOLDER) {
    throw new InstalledModuleRefused({
      code: 'MODULES_FOLDER_INVALID',
      text: `${shown(absolute)} is not an lf-modules folder. Pass the lf-modules folder that listen-fire install wrote, such as ./lf-modules.`,
    });
  }
  return verifyProject(dirname(absolute));
}

/** Every module `listen-fire install` placed, ready for `createEmbeddedHost`, in byte order of names. The first refused module throws before any component loads, and each is loaded from the bytes that were checked.
 *  `moduleHost` is what the product lends a module that declares it: a module that declares `models` is refused at load without `moduleHost.models`. */
export async function loadInstalledModules(folder: string, options: { lendAnyAddress?: boolean; moduleHost?: ModuleHostLending } = {}): Promise<PackagedModule[]> {
  const verdicts = await verifyInstalled(folder);
  const ready: VerifiedModule[] = [];
  for (const verdict of verdicts.values()) {
    if ('refused' in verdict) throw verdict.refused;
    ready.push(verdict.ready);
  }
  // No role contract exists in this release, so nothing that fills a role starts, and nothing else loads before it is said.
  for (const { name, role } of ready) {
    if (role !== undefined) {
      throw new InstalledModuleRefused({
        code: 'MODULE_ROLE_NOT_SUPPORTED',
        text: `${name} fills the ${role} role. This release of @listen-fire/embed cannot run a module that fills a role yet.`,
      });
    }
  }
  return Promise.all(
    ready.map(async ({ name, bytes, reaches, reachesAnyHost, addressField, capabilities }) => {
      const bare = name.slice(name.lastIndexOf('/') + 1);
      const module = await loadComponentBytes(bytes, {
        name: bare,
        shown: `lf-modules/${name}/module.wasm`,
        reaches,
        reachesAnyHost: reachesAnyHost !== null,
        ...(addressField !== null ? { addressField, lendAnyAddress: options.lendAnyAddress === true } : {}),
        declared: { package: name, capabilities },
        ...(options.moduleHost !== undefined ? { moduleHost: options.moduleHost } : {}),
      });
      return { module, package: name };
    }),
  );
}

/** A project folder, as a command run in it reads it. The shared cases run
 *  through here, since some make `lf-modules` itself missing, a file or a link. */
export async function verifyProject(project: string): Promise<Map<string, ModuleVerdict>> {
  const modulesFolder = join(project, MODULES_FOLDER);
  const lock = readLock(await readLockBytes({ project, modulesFolder }));
  const verdicts = new Map<string, ModuleVerdict>();
  for (const locked of lock.modules) {
    try {
      verdicts.set(locked.name, { ready: await verifyModule(locked, { modulesFolder }) });
    } catch (error) {
      if (!(error instanceof InstalledModuleRefused)) throw error;
      verdicts.set(locked.name, { refused: error });
    }
  }
  return verdicts;
}

async function readLockBytes(paths: { project: string; modulesFolder: string }): Promise<Uint8Array> {
  const lockPath = join(paths.project, 'lf.lock');
  try {
    const found = await lstat(lockPath);
    if (found.isSymbolicLink()) throw lockUnreadable('it is a link, and @listen-fire/embed reads lf.lock only as a real file');
    if (!found.isFile()) throw lockUnreadable('it is not a regular file');
    return await readFile(lockPath);
  } catch (error) {
    if (error instanceof InstalledModuleRefused) throw error;
    if (errorCode(error) === 'ENOENT') {
      throw new InstalledModuleRefused({
        code: 'LOCK_MISSING',
        text: `there is no lf.lock beside ${shown(paths.modulesFolder)}. Copy lf.lock with lf-modules, or run listen-fire install where lf.lock is.`,
      });
    }
    throw lockUnreadable(systemError(error));
  }
}

/** A path on the way to a module's files, and what it must be. */
interface Place {
  path: string;
  shown: string;
  is: 'folder' | 'file';
}

async function verifyModule(locked: LockedModule, paths: { modulesFolder: string }): Promise<VerifiedModule> {
  // A Node entry has no lf-module.json and no module.wasm, so it is refused before any folder is looked at.
  if (locked.runs === 'node') {
    throw new InstalledModuleRefused({
      code: 'MODULE_KIND_NOT_INSTALLABLE',
      text: `${locked.name} ${locked.version} runs as a Node process (runs: node, npm package ${locked.node.package}). @listen-fire/embed does not start Node modules.`,
    });
  }
  const { name, version, manifest } = locked;
  const [scope, bare] = moduleFolder(locked.module);
  // The folder is the caller's text and is shown escaped; the rest of each path
  // is a module name, which admits no character the escape rule writes.
  const at = (...parts: string[]) => ({ path: join(paths.modulesFolder, ...parts), shown: [shown(paths.modulesFolder), ...parts].join('/') });
  const refused = (code: InstalledRefusalCode, text: string) => new InstalledModuleRefused({ code, text });
  const linked = (place: { shown: string }) =>
    refused(
      'MODULE_FOLDER_LINKED',
      `${place.shown} is a link. @listen-fire/embed reads modules only in real folders under lf-modules/. Remove the link, then run listen-fire install.`,
    );
  const notInstalled = () => refused('MODULE_NOT_INSTALLED', `${name} is pinned in lf.lock but is not in lf-modules/. Run listen-fire install to fetch it.`);
  const notReadable = (place: { shown: string }, why: string) => refused('MODULE_NOT_READABLE', `${place.shown} cannot be read: ${why}.`);
  const refuseKind = (place: Place, found: Stats) => {
    if (found.isSymbolicLink()) throw linked(place);
    if (place.is === 'folder' && !found.isDirectory()) throw notReadable(place, 'it is not a folder');
    if (place.is === 'file' && !found.isFile()) throw notReadable(place, 'it is not a regular file');
  };
  const read = async (place: { path: string; shown: string }): Promise<Buffer> => {
    try {
      return await readFile(place.path);
    } catch (error) {
      if (errorCode(error) === 'ENOENT') throw notInstalled();
      throw notReadable(place, systemError(error));
    }
  };

  // Step 1: a path that cannot be looked at ends the step; the read below says why.
  const folder = (...parts: string[]): Place => ({ ...at(...parts), is: 'folder' });
  for (const place of [folder(), folder(scope), folder(scope, bare), { ...at(scope, bare, 'lf-module.json'), is: 'file' } satisfies Place]) {
    const found = await lstat(place.path).catch(() => undefined);
    if (found === undefined) break;
    refuseKind(place, found);
  }
  // Step 2.
  const manifestBytes = await read(at(scope, bare, 'lf-module.json'));
  // Step 3.
  const mismatch = () =>
    refused('MODULE_MANIFEST_MISMATCH', `lf-modules/${name}/lf-module.json is not the manifest lf.lock pins. Run listen-fire install to fetch it again.`);
  const manifestText = utf8Text(manifestBytes);
  if (manifestText === undefined) throw mismatch();
  let installedManifest: JsonValue;
  try {
    installedManifest = parseJson(manifestText);
  } catch (error) {
    if (error instanceof NotJson) throw mismatch();
    throw error;
  }
  if (!sameJson(installedManifest, manifest.value)) throw mismatch();
  // Step 4.
  switch (locked.runs) {
    case 'component':
      break;
    case 'remote':
      throw refused(
        'MODULE_KIND_NOT_INSTALLABLE',
        `${name} ${version} runs on a remote server (runs: remote). This release of @listen-fire/embed cannot load that kind of module yet.`,
      );
    case 'mcp':
      throw refused(
        'MODULE_KIND_NOT_INSTALLABLE',
        `${name} ${version} is settings for an MCP server (runs: mcp). This release of @listen-fire/embed cannot load that kind of module yet.`,
      );
    default:
      return unreachable(locked);
  }
  // Step 5.
  const wasm: Place = { ...at(scope, bare, 'module.wasm'), is: 'file' };
  const wasmFound = await lstat(wasm.path).catch((error: unknown) => {
    if (errorCode(error) === 'ENOENT') throw notInstalled();
    throw notReadable(wasm, systemError(error));
  });
  refuseKind(wasm, wasmFound);
  const bytes = await read(wasm);
  const pinned = locked.checksum;
  const found = `sha256:${createHash('sha256').update(bytes).digest('hex')}`;
  if (found !== pinned) {
    throw refused(
      'MODULE_CHECKSUM_MISMATCH',
      `lf-modules/${name}/module.wasm is not the file lf.lock pins (lf.lock: ${pinned.slice(0, 19)}, the file: ${found.slice(0, 19)}). Run listen-fire install to fetch it again.`,
    );
  }
  // Step 6. The lock's manifest is the one checked; its numbers are whole, so
  // read as big integers they keep every digit.
  const major = BigInt(locked.manifest.protocol);
  const minor = BigInt(manifest.protocolMinor);
  if (major !== BigInt(MANIFEST_PROTOCOL_VERSION) || minor > BigInt(PROTOCOL_MINOR)) {
    const remedy = major < BigInt(MANIFEST_PROTOCOL_VERSION) ? `Add a later version of ${name}.` : `Upgrade @listen-fire/embed, or add an earlier version of ${name}.`;
    throw refused(
      'MODULE_PROTOCOL_UNSPOKEN',
      `${name} ${version} needs adapter protocol ${major}.${minor}. @listen-fire/embed speaks ${MANIFEST_PROTOCOL_VERSION}.0 to ${MANIFEST_PROTOCOL_VERSION}.${PROTOCOL_MINOR}. ${remedy}`,
    );
  }
  return { name, role: locked.role, version, reaches: manifest.reaches, reachesAnyHost: manifest.reachesAnyHost, addressField: manifest.addressField, capabilities: manifest.capabilities, bytes: new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength) };
}

// Node's text for a failed call ends with the path, which is the caller's; the
// part before it is the system's own. Read by shape, not `instanceof`: Node's
// own errors may come from another realm than this module's `Error`.
function systemError(error: unknown): string {
  const message = typeof error === 'object' && error !== null && 'message' in error && typeof error.message === 'string' ? error.message : String(error);
  return shown(message.split(', ')[0]);
}
