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
import { loadModuleBytes, type ModuleHostLending, type NodeRole } from 'module-kit/component_host';
import { loadRoleBytes } from 'module-kit/component_role_host';

import type { PackagedModule } from '.';
import type { PackagedPlugin } from './plugins';
import { checkNodeStart } from './node_module';
import { packagedRole, type PackagedRole } from './roles';

import {
  InstalledModuleRefused,
  NotJson,
  errorCode,
  lockUnreadable,
  moduleFolder,
  parseJson,
  readLock,
  readLockEntry,
  readLockRoot,
  sameJson,
  shown,
  unreachable,
  utf8Text,
  type EntryRefusals,
  type InstalledRefusalCode,
  type JsonValue,
  type LockedModule,
} from './installed_lock';

export { InstalledModuleRefused, type InstalledRefusalCode };

export interface VerifiedModule {
  /** The written form: `role=@scope/name` for a module that fills a role. */
  readonly name: string;
  readonly role: WireCoreSlotShape | undefined;
  readonly version: string;
  readonly reaches: readonly string[];
  /** Its manifest's sentence of why it may reach any host, or null. */
  readonly reachesAnyHost: string | null;
  /** Its manifest's address field (`addressField`), or null. */
  readonly addressField: string | null;
  /** What its lock manifest declares it is lent (`"capabilities"`). */
  readonly capabilities: readonly string[];
  /** A copy of the bytes that were checked, made at each read: changing it changes nothing that loads. */
  readonly bytes: Uint8Array;
}

export type ModuleVerdict = { ready: VerifiedModule } | { refused: InstalledModuleRefused };

const MODULES_FOLDER = 'lf-modules';

/** What each verdict this file made keeps privately: the checked bytes (never handed out) and how a load failure names them. A verdict absent here was not made by a check. */
const issued = new WeakMap<VerifiedModule, { bytes: Uint8Array; shown: string }>();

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

/** What `loadInstalledModules` and `loadVerifiedModules` are given beside the modules. */
export interface InstalledLoading {
  /** Lend a credential's address on any scheme and port (`ComponentLoading.lendAnyAddress`). Default false. */
  lendAnyAddress?: boolean;
  /** What the product lends a module that declares it. A module that declares `models` is lent the models role
   *  when `roles` names its module, else `moduleHost.models`; with neither it is refused at load. Given both, the load is refused. */
  moduleHost?: ModuleHostLending;
  /** The installed module that fills each role, named as lf.yaml's `core:` names it (`{ models: { module: '@lf/anthropic' } }`),
   *  with what it is given. A role left out runs no installed module, and an installed role module that no role names is
   *  not started (its file is still checked against the lock): listen-fire runs only the module lf.yaml names for a role. A named module that is not installed in
   *  that role is refused in listen-fire's words. */
  roles?: Readonly<Partial<Record<NodeRole, RoleChoice>>>;
}

/** The module that fills one role, and what it is given. */
export interface RoleChoice {
  /** The module's name as the modules list and lf.yaml write it, with no role: `@lf/anthropic`. */
  module: string;
  /** The settings `listen-fire connect` would store for it. */
  settings?: Readonly<Record<string, string>>;
  /** The product's own address for the module's vendor. */
  baseUrlOverride?: string;
  callDeadlineMs?: number;
}

/** Every module `listen-fire install` placed, ready for `createEmbeddedHost`, in byte order of names: an adapter
 *  module, a plugin module that offers functions, and a module that fills the models, judge, files or OCR role. The
 *  first refused module throws before any component loads, and each is loaded from the bytes that were checked.
 *  A Node module that fills no role is left for `startInstalledNodeModule` (`nodeModulesIn` names each): it is
 *  checked as its start checks it, and nothing of it runs. A Node module held in a role is refused. */
export async function loadInstalledModules(folder: string, options: InstalledLoading = {}): Promise<Array<PackagedModule | PackagedPlugin | PackagedRole>> {
  const verdicts = await verifyInstalled(folder);
  const project = dirname(resolve(folder));
  const left = new Set(await nodeModulesIn(folder));
  const ready: VerifiedModule[] = [];
  for (const [name, verdict] of verdicts) {
    if (left.has(name)) {
      await checkNodeStart({ project, name });
      continue;
    }
    if ('refused' in verdict) throw verdict.refused;
    ready.push(verdict.ready);
  }
  return loadReady(ready, options);
}

/** The names lf.lock in the project of `folder` (its lf-modules folder) holds a Node module under that fills no role,
 *  in byte order: each is started with `startInstalledNodeModule({ project, name })`, and `loadInstalledModules` leaves it. */
export async function nodeModulesIn(folder: string): Promise<string[]> {
  const absolute = resolve(folder);
  if (basename(absolute) !== MODULES_FOLDER) {
    throw new InstalledModuleRefused({
      code: 'MODULES_FOLDER_INVALID',
      text: `${shown(absolute)} is not an lf-modules folder. Pass the lf-modules folder that listen-fire install wrote, such as ./lf-modules.`,
    });
  }
  const lock = readLock(await readLockBytes({ project: dirname(absolute), modulesFolder: absolute }));
  return lock.modules.filter((locked) => locked.runs === 'node' && locked.role === undefined).map((locked) => locked.name);
}

/** Loads entries that `verifyLockEntry` or `verifyInstalled` answered ready, as `loadInstalledModules` loads what it checked: the roles are chosen first, then each component loads from the bytes that were checked. */
export async function loadVerifiedModules(ready: readonly VerifiedModule[], options: InstalledLoading = {}): Promise<Array<PackagedModule | PackagedPlugin | PackagedRole>> {
  return loadReady(ready, options);
}

/** The roles a Node host runs an installed module of. */
const NODE_ROLES: readonly NodeRole[] = ['models', 'judge', 'files', 'ocr'];
const isNodeRole = (role: string): role is NodeRole => NODE_ROLES.some((known) => known === role);

/**
 * The module each role named in `roles` runs, as listen-fire's `core:` picks it (`crates/lf/src/core.rs` `CoreChoice::of`):
 * a name is looked up in the lock under the role it is given (`role=name`), so a module installed in another role, or
 * not at all, is not found. Every refusal is said before anything loads.
 */
function chosenRoles(ready: readonly VerifiedModule[], roles: Readonly<Partial<Record<string, RoleChoice>>>): Map<NodeRole, { module: VerifiedModule; given: RoleChoice }> {
  const chosen = new Map<NodeRole, { module: VerifiedModule; given: RoleChoice }>();
  for (const [role, given] of Object.entries(roles)) {
    if (given === undefined) continue;
    // A JavaScript caller's object is not held to RoleChoice: its shape is checked here, before the role is.
    const keyRoleAt = role.indexOf('=');
    if (keyRoleAt !== -1) {
      throw new InstalledModuleRefused({
        code: 'MODULE_NAME_INVALID',
        text: `roles["${shown(role)}"]: a role entry is keyed by its role alone and names its module: roles: { ${shown(role.slice(0, keyRoleAt))}: { module: "${shown(role.slice(keyRoleAt + 1))}" } }.`,
      });
    }
    if (!isNodeRole(role)) {
      throw new InstalledModuleRefused({
        code: 'MODULE_ROLE_NOT_SUPPORTED',
        text: `roles.${shown(role)}: @listen-fire/embed runs installed modules of the models, judge, files and ocr roles; give the ${shown(role)} part to createEmbeddedHost as an object of your own.`,
      });
    }
    const name: unknown = typeof given === 'object' && given !== null ? Reflect.get(given, 'module') : undefined;
    if (typeof name !== 'string') {
      throw new InstalledModuleRefused({
        code: 'MODULE_NAME_INVALID',
        text: `roles.${role}.module is required: a role entry names its module, as roles: { ${role}: { module: "@lf/anthropic" } }.`,
      });
    }
    const roleAt = name.indexOf('=');
    if (roleAt !== -1) {
      throw new InstalledModuleRefused({ code: 'MODULE_NAME_INVALID', text: `roles.${role}.module: write "${shown(name.slice(roleAt + 1))}": the key gives the role.` });
    }
    const written = `${role}=${name}`;
    const module = ready.find((each) => each.name === written);
    if (module === undefined) {
      throw new InstalledModuleRefused({
        code: 'MODULE_NOT_INSTALLED',
        text: `roles.${role}.module: "${shown(name)}" is not installed as ${shown(written)}. To install it: listen-fire add ${shown(written)}, then listen-fire connect ${shown(written)}`,
      });
    }
    chosen.set(role, { module, given });
  }
  return chosen;
}

/** The tool's commands that fill the models role, in its words (`crates/lf/src/models_role.rs` `empty`). */
const FILL_MODELS = 'listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" }';

async function loadReady(ready: readonly VerifiedModule[], options: InstalledLoading): Promise<Array<PackagedModule | PackagedPlugin | PackagedRole>> {
  const checked = ready.map((module, at) => {
    const kept = issued.get(module);
    if (kept === undefined) {
      const named = typeof module === 'object' && module !== null && 'name' in module && typeof module.name === 'string' ? ` (${module.name})` : '';
      throw new TypeError(`loadVerifiedModules loads only modules that verifyLockEntry or verifyInstalled answered ready: element ${at}${named} was not (a copy or a spread of a verdict is not the verdict)`);
    }
    return { module, kept };
  });
  const chosen = chosenRoles(ready, options.roles ?? {});
  const choiceOf = new Map([...chosen].map(([role, { module, given }]) => [module, { role, given }]));
  const models = chosen.get('models')?.module;
  const judge = chosen.get('judge')?.module;
  if (judge !== undefined && judge.capabilities.includes('models') && models === undefined) {
    throw new InstalledModuleRefused({ code: 'MODELS_ROLE_EMPTY', text: `the judge module ${judge.name} asks a model, and nothing fills the models role: ${FILL_MODELS}` });
  }
  if (models !== undefined && options.moduleHost?.models !== undefined) {
    throw new Error(`${models.name} fills the models role (roles.models) and moduleHost.models was given: both would lend the models role to the modules that declare models. Pass one of them.`);
  }

  type Checked = (typeof checked)[number];
  const loadRole = async ({ module, kept }: Checked, choice: { role: NodeRole; given: RoleChoice }, lent: { models?: Extract<PackagedRole, { role: 'models' }> } = {}): Promise<PackagedRole> => {
    const { name, reaches, reachesAnyHost, capabilities } = module;
    const { role, given } = choice;
    return packagedRole(
      await loadRoleBytes(kept.bytes, {
        role,
        name: name.slice(name.lastIndexOf('/') + 1),
        shown: kept.shown,
        reaches,
        reachesAnyHost: reachesAnyHost !== null,
        declared: { package: name, capabilities },
        settings: given.settings ?? {},
        ...(given.baseUrlOverride !== undefined ? { baseUrlOverride: given.baseUrlOverride } : {}),
        ...(given.callDeadlineMs !== undefined ? { callDeadlineMs: given.callDeadlineMs } : {}),
        ...(lent.models !== undefined ? { models: lent.models.asked } : {}),
      }),
    );
  };
  // The models role first: the judge and the modules that declare models are lent it.
  const modelsEntry = checked.find(({ module }) => module === models);
  const modelsChoice = models === undefined ? undefined : choiceOf.get(models);
  const loadedModels = modelsEntry === undefined || modelsChoice === undefined ? undefined : await loadRole(modelsEntry, modelsChoice);
  const modelsRole = loadedModels?.role === 'models' ? loadedModels : undefined;
  const moduleHost: ModuleHostLending | undefined = modelsRole !== undefined ? { ...options.moduleHost, models: modelsRole.hostModels } : options.moduleHost;
  // A role module no role names fills nothing, and is not started; its bytes were checked with the lock's.
  const loading = checked.filter(({ module }) => module.role === undefined || choiceOf.has(module));
  return Promise.all(
    loading.map(async ({ module, kept }): Promise<PackagedModule | PackagedPlugin | PackagedRole> => {
      if (loadedModels !== undefined && module === models) return loadedModels;
      const choice = choiceOf.get(module);
      if (choice !== undefined) return loadRole({ module, kept }, choice, modelsRole !== undefined ? { models: modelsRole } : {});
      const { name, reaches, reachesAnyHost, addressField, capabilities } = module;
      const bare = name.slice(name.lastIndexOf('/') + 1);
      const loaded = await loadModuleBytes(kept.bytes, {
        name: bare,
        shown: kept.shown,
        reaches,
        reachesAnyHost: reachesAnyHost !== null,
        ...(addressField !== null ? { addressField, lendAnyAddress: options.lendAnyAddress === true } : {}),
        declared: { package: name, capabilities },
        ...(moduleHost !== undefined ? { moduleHost } : {}),
      });
      return loaded.kind === 'plugin' ? { plugin: loaded, package: name } : { module: loaded, package: name };
    }),
  );
}

/** A `Uint8Array` or a `Buffer`, from this realm or another (a `vm` context, a worker): `instanceof` would refuse the other realm's. A `DataView` and a typed array of another element kind have another tag. */
function isBytes(value: unknown): value is Uint8Array {
  return ArrayBuffer.isView(value) && Object.prototype.toString.call(value) === '[object Uint8Array]';
}

/** One lock entry, as `lf.lock` holds it under `modules[name]` (the JSON text, read by digits), against the bytes a host keeps for it. Reads the entry as lock format 2. Nothing is read from disk and no network is used. The bytes are copied once, and the copy is what is hashed and what a verdict holds: the caller's array may change afterwards. */
export function verifyLockEntry(input: { name: string; entry: string; bytes: Uint8Array }): ModuleVerdict {
  const { name } = input;
  if (!isBytes(input.bytes)) throw new TypeError('verifyLockEntry needs "bytes" to be a Uint8Array (or a Buffer), the module\'s file');
  const given = input.bytes;
  const refusals: EntryRefusals = {
    unreadable: (what) => new InstalledModuleRefused({ code: 'LOCK_UNREADABLE', text: `the lock entry given for ${shown(name)} cannot be read: ${what}. Give the entry as listen-fire install wrote it; lockEntryText gives it.` }),
    fieldUnknown: (field) =>
      new InstalledModuleRefused({
        code: 'LOCK_FIELD_UNKNOWN',
        text: `the lock entry given for ${shown(name)} has a field @listen-fire/embed does not know: ${field}. A newer listen-fire wrote it. Upgrade @listen-fire/embed.`,
      }),
  };
  try {
    let entry: JsonValue;
    try {
      entry = parseJson(input.entry);
    } catch (error) {
      if (error instanceof NotJson) throw refusals.unreadable(`it is not JSON (${shown(error.message)})`);
      throw error;
    }
    const locked = readLockEntry({ name, entry, holdsRoles: true, refusals });
    const bytesText = (pinned: string, found: string) =>
      new InstalledModuleRefused({
        code: 'MODULE_CHECKSUM_MISMATCH',
        text: `the bytes given for ${shown(name)} are not the file its lock entry pins (the entry: ${pinned.slice(0, 19)}, the bytes: ${found.slice(0, 19)}). Install the module again.`,
      });
    const component = componentEntry(locked);
    // After the entry's form and kind are accepted: an entry refused before the checksum costs no copy.
    const bytes = new Uint8Array(given.buffer, given.byteOffset, given.byteLength).slice();
    return { ready: checkBytes({ locked: component, bytes, shown: name, mismatch: bytesText }) };
  } catch (error) {
    if (error instanceof InstalledModuleRefused) return { refused: error };
    throw error;
  }
}

/** The entry `lf.lock` holds for one module, as the JSON text `verifyLockEntry` takes. The lock is read as the folder path reads it (its format, its fields, its text), and every number keeps the digits it was written with. A module the lock does not hold is refused by name. */
export function lockEntryText(lockText: string, name: string): string {
  const entry = readLockRoot(lockText).modules.get(name);
  if (entry === undefined) {
    throw new InstalledModuleRefused({ code: 'MODULE_NOT_INSTALLED', text: `lf.lock holds no entry for ${shown(name)}. Run listen-fire install to fetch it.` });
  }
  return jsonText(entry);
}

function jsonText(value: JsonValue): string {
  switch (value.kind) {
    case 'null':
      return 'null';
    case 'boolean':
      return String(value.value);
    case 'number':
      return value.text;
    case 'string':
      return JSON.stringify(value.value);
    case 'array':
      return `[${value.items.map(jsonText).join(',')}]`;
    case 'object':
      return `{${[...value.fields].map(([key, field]) => `${JSON.stringify(key)}:${jsonText(field)}`).join(',')}}`;
    default:
      return unreachable(value);
  }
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

export async function readLockBytes(paths: { project: string; modulesFolder: string }): Promise<Uint8Array> {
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
  if (locked.runs === 'node') throw kindRefusal(locked);
  const { name, manifest } = locked;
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
  const component = componentEntry(locked);
  // Step 5.
  const wasm: Place = { ...at(scope, bare, 'module.wasm'), is: 'file' };
  const wasmFound = await lstat(wasm.path).catch((error: unknown) => {
    if (errorCode(error) === 'ENOENT') throw notInstalled();
    throw notReadable(wasm, systemError(error));
  });
  refuseKind(wasm, wasmFound);
  const bytes = await read(wasm);
  return checkBytes({
    locked: component,
    bytes: new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength),
    shown: `lf-modules/${name}/module.wasm`,
    mismatch: (pinned, found) =>
      refused(
        'MODULE_CHECKSUM_MISMATCH',
        `lf-modules/${name}/module.wasm is not the file lf.lock pins (lf.lock: ${pinned.slice(0, 19)}, the file: ${found.slice(0, 19)}). Run listen-fire install to fetch it again.`,
      ),
  });
}

type LockedComponent = Extract<LockedModule, { runs: 'component' }>;

/** The kinds of entry this package cannot load are refused by name, before any bytes are looked at. */
function componentEntry(locked: LockedModule): LockedComponent {
  if (locked.runs === 'component') return locked;
  throw kindRefusal(locked);
}

function kindRefusal(locked: Exclude<LockedModule, { runs: 'component' }>): InstalledModuleRefused {
  const { name, version } = locked;
  const refuse = (text: string) => new InstalledModuleRefused({ code: 'MODULE_KIND_NOT_INSTALLABLE', text });
  switch (locked.runs) {
    case 'node':
      return refuse(
        locked.role === undefined
          ? `${name} ${version} runs as a Node process (runs: node, npm package ${locked.node.package}). loadInstalledModules loads only components. Start it with startInstalledNodeModule.`
          : `${name} ${version} runs as a Node process (runs: node, npm package ${locked.node.package}). @listen-fire/embed does not start a Node module that fills a role.`,
      );
    case 'remote':
      return refuse(`${name} ${version} runs on a remote server (runs: remote). This release of @listen-fire/embed cannot load that kind of module yet.`);
    case 'mcp':
      return refuse(`${name} ${version} is settings for an MCP server (runs: mcp). This release of @listen-fire/embed cannot load that kind of module yet.`);
    default:
      return unreachable(locked);
  }
}

/** The checksum, then the protocol, whatever the bytes came from. The caller hands over bytes nothing else will write: the verdict keeps them, and gives out copies. The lock's manifest is the one checked; its numbers are whole, so read as big integers they keep every digit. */
function checkBytes(input: { locked: LockedComponent; bytes: Uint8Array; shown: string; mismatch: (pinned: string, found: string) => InstalledModuleRefused }): VerifiedModule {
  const { locked, bytes } = input;
  const { name, version, manifest } = locked;
  const found = `sha256:${createHash('sha256').update(bytes).digest('hex')}`;
  if (found !== locked.checksum) throw input.mismatch(locked.checksum, found);
  const major = BigInt(manifest.protocol);
  const minor = BigInt(manifest.protocolMinor);
  if (major !== BigInt(MANIFEST_PROTOCOL_VERSION) || minor > BigInt(PROTOCOL_MINOR)) {
    const remedy = major < BigInt(MANIFEST_PROTOCOL_VERSION) ? `Add a later version of ${name}.` : `Upgrade @listen-fire/embed, or add an earlier version of ${name}.`;
    throw new InstalledModuleRefused({
      code: 'MODULE_PROTOCOL_UNSPOKEN',
      text: `${name} ${version} needs adapter protocol ${major}.${minor}. @listen-fire/embed speaks ${MANIFEST_PROTOCOL_VERSION}.0 to ${MANIFEST_PROTOCOL_VERSION}.${PROTOCOL_MINOR}. ${remedy}`,
    });
  }
  const ready: VerifiedModule = Object.freeze({
    name,
    role: locked.role,
    version,
    reaches: Object.freeze([...manifest.reaches]),
    reachesAnyHost: manifest.reachesAnyHost,
    addressField: manifest.addressField,
    capabilities: Object.freeze([...manifest.capabilities]),
    get bytes() {
      return new Uint8Array(bytes);
    },
  });
  issued.set(ready, { bytes, shown: input.shown });
  return ready;
}

// Node's text for a failed call ends with the path, which is the caller's; the
// part before it is the system's own. Read by shape, not `instanceof`: Node's
// own errors may come from another realm than this module's `Error`.
function systemError(error: unknown): string {
  const message = typeof error === 'object' && error !== null && 'message' in error && typeof error.message === 'string' ? error.message : String(error);
  return shown(message.split(', ')[0]);
}
