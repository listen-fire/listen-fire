// Starting a module that `listen-fire add` placed as a Node program (a lock entry with `node:`), as listen-fire starts
// one (crates/lf/src/node_start.rs): the folder is checked against lf.lock and npm's record of the tree it placed, the
// install entry the package ships (`lf-external.yaml`) is read and checked, and its command is run with this process's
// Node, a token of its own at the product's doors, and nothing else of this process's environment. The module is then
// called over adapter protocol 2 as the tool calls it. No install record of this machine is read: a product that calls
// `startInstalledNodeModule` has agreed to run the module by calling it.

import { spawn, type ChildProcess } from 'node:child_process';
import { createHash, randomBytes, timingSafeEqual } from 'node:crypto';
import { lstat, readFile, realpath } from 'node:fs/promises';
import { join, resolve, sep } from 'node:path';
import { createInterface } from 'node:readline';

import { BUDGET_SPENT_MESSAGE, CORE_SLOTS, type AdapterManifest, type HostModelBudgetRefusalShape, type WireCredentialDeclarationShape } from 'engine-contracts';
import type { AdapterModuleDefinition, LentFiles, ModuleCredential } from 'module-kit';
import { adapterProtocolMethods } from 'module-kit/adapter_protocol';
import type { Adapter } from 'movement-engine/public/adapter';
import type { DocumentStore } from 'movement-engine/public/files';
import { callDeadlineOf, createRemoteAdapter, fetchRemoteManifest, type RemoteManifest } from 'movement-engine/public/modules';
import { contentVersion, type SecretFields, type SecretRecord, type SecretsFamily } from 'movement-engine/public/secrets';
import { parse as parseYaml } from 'yaml';

import type { PackagedModule } from '.';
import { readLockBytes } from './installed';
import { InstalledModuleRefused, moduleFolder, readLock, shown, type InstalledRefusalCode, type LockedModule } from './installed_lock';

export interface NodeModuleStart {
  /** The folder holding lf.lock and lf-modules/. */
  project: string;
  /** The module's key in lf.lock: `@acme/crm`. */
  name: string;
  /** Where the module reaches this product's doors (LF_HOST_URL). Absent: it is told none. */
  hostUrl?: string;
  /** How long one call to the module may take, its answer read whole. Default 600000, listen-fire's `callTimeout`. */
  callDeadlineMs?: number;
  /** How long it has to print `listening <port>`. Default 30000, listen-fire's `startTimeout`. */
  startTimeoutMs?: number;
}

export interface StartedNodeModule {
  /** What `createEmbeddedHost({ modules })` takes; a program connects it by its name in lf.lock. A call made after
   *  its process ended on its own starts it again first, with its checks made again, a new token and a new port, as
   *  listen-fire starts a module again at its next use; a start that fails fails that call. */
  module: PackagedModule;
  /** Ends its process, and its token is held by nobody after; a call after it is refused. */
  stop(): Promise<void>;
}

/** A started module as a door sees it: its name in lf.lock and what its install entry declares. */
export interface StartedModuleHolder {
  name: string;
  capabilities: readonly string[];
}

const DEFAULT_START_TIMEOUT_MS = 30_000;
/** As many lines of a process's error output as a refusal quotes. */
const LAST_LINES = 5;
const MODULES_FOLDER = 'lf-modules';
/** npm's record of the tree it placed, inside the module's folder. */
const PLACED_RECORD = 'node_modules/.package-lock.json';
const KINDS = ['adapter', 'plugin', 'core'] as const;

/** Every token a started module holds, by the SHA-256 of its `Authorization` value, so a lookup compares digests of one length. */
const holders = new Map<string, { digest: Buffer; holder: StartedModuleHolder }>();

/** The started module that holds `authorization` (`Bearer <LF_HOST_TOKEN>`), or undefined. A product's door asks this first. */
export function startedModuleOf(authorization: string): StartedModuleHolder | undefined {
  const presented = digestOf(authorization);
  let found: StartedModuleHolder | undefined;
  for (const { digest, holder } of holders.values()) {
    if (timingSafeEqual(digest, presented) && found === undefined) found = holder;
  }
  return found;
}

/** The models door's verdict, in the tool's words (crates/lf/src/host_tokens.rs `may_ask_models`): undefined when it may ask. */
export function modelsRefusal(started: StartedModuleHolder): string | undefined {
  if (started.capabilities.includes('models')) return undefined;
  return `${started.name} asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)`;
}

/** The models door's answer to an ask whose budget is spent (zero or less), in listen-fire's words; undefined for any
 *  other ask. A product answers it with 200 before it asks a model. No price floor is read: the ask is refused only
 *  once the figure it carries is spent. */
export function budgetRefusal(request: unknown): HostModelBudgetRefusalShape | undefined {
  const budget = fieldOf(request, 'budget');
  const remaining = fieldOf(budget, 'remainingMicrodollars');
  if (typeof remaining !== 'number' || remaining > 0) return undefined;
  return { error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE }, cost: [] };
}

/** Start the Node module lf.lock holds as `name` in `project`, once every check passed, and hand back what a host is given. */
export async function startInstalledNodeModule(start: NodeModuleStart): Promise<StartedNodeModule> {
  const startTimeoutMs = start.startTimeoutMs ?? DEFAULT_START_TIMEOUT_MS;
  if (!(Number.isInteger(startTimeoutMs) && startTimeoutMs >= 1 && startTimeoutMs <= 2_147_483_647)) {
    throw new TypeError(`startTimeoutMs must be a whole number of milliseconds from 1 to 2147483647; this is ${String(startTimeoutMs)}`);
  }
  if (start.callDeadlineMs !== undefined) callDeadlineOf(start.callDeadlineMs);
  const checked = await checkedStart(start);
  const first = await launched({ checked, hostUrl: start.hostUrl, startTimeoutMs });
  const supervisor = supervised({ first, again: async () => launched({ checked: await checkedStart(start), hostUrl: start.hostUrl, startTimeoutMs }), name: checked.name });
  try {
    const deadline = start.callDeadlineMs !== undefined ? { callDeadlineMs: start.callDeadlineMs } : {};
    const manifest = await fetchRemoteManifest({ adapterType: checked.entry.name, teamId: '', baseUrl: baseUrlOf(first), authStrategy: { kind: 'bearer' }, ...deadline }, first.moduleToken);
    refuseUnserved({ name: checked.name, manifest });
    const module = remoteDefinition({ name: checked.name, lease: supervisor.lease, manifest, authField: checked.entry.auth?.field, ...deadline });
    return { module: { module, package: checked.name }, stop: supervisor.stop };
  } catch (error) {
    await supervisor.stop();
    throw error;
  }
}

const baseUrlOf = (running: Running): string => `http://127.0.0.1:${running.port}/`;

/** The module's process as its calls reach it (`crates/lf/src/module_hosts.rs` `ModuleProcess::lease`): the one
 *  running, else, once it ended on its own, one started again, its checks made again, before the call is sent. One
 *  start per call that finds it ended, as listen-fire makes; a start that fails fails that call, and the next call
 *  starts it again. Nothing is sent to the address of a process seen to have ended. */
function supervised(input: { first: Running; again: () => Promise<Running>; name: string }): { lease: () => Promise<Running>; stop: () => Promise<void> } {
  const { again, name } = input;
  let current = input.first;
  let starting: Promise<Running> | undefined;
  let stopped = false;
  const lease = async (): Promise<Running> => {
    if (stopped) throw new Error(`${name} was stopped (its stop() was called): nothing is sent to it after. Start it again with startInstalledNodeModule.`);
    const ended = current.ended();
    if (ended === undefined) return current;
    starting ??= (async () => {
      process.stderr.write(`@listen-fire/embed: ${name} exited (${ended}); starting it again\n`);
      const running = await again();
      if (stopped) {
        await running.stop();
        throw new Error(`${name} was stopped (its stop() was called) while it was started again: nothing is sent to it after.`);
      }
      current = running;
      return running;
    })().finally(() => {
      starting = undefined;
    });
    return starting;
  };
  const stop = async (): Promise<void> => {
    stopped = true;
    await starting?.catch(() => undefined);
    await current.stop();
  };
  return { lease, stop };
}

// ── The checks before a start ──────────────────────────────────────────────

/** The checks `startInstalledNodeModule` makes before anything runs, made alone: `loadInstalledModules` checks a Node
 *  module it leaves as it checks every entry's file. */
export async function checkNodeStart(start: { project: string; name: string }): Promise<void> {
  await checkedStart(start);
}

/** The install entry as the tool reads it (`ExternalManifest`), each field its default when absent. */
interface InstallEntry {
  name: string;
  kind: string;
  protocol: number;
  command: readonly string[] | undefined;
  url: string | undefined;
  module: string | undefined;
  component: string | undefined;
  auth: { kind: string; field: string } | undefined;
  webhook: { signature: string } | undefined;
  env: Readonly<Record<string, string>>;
  slot: string | undefined;
  settings: readonly unknown[];
  capabilities: readonly string[];
}

/** What a start runs, once every check passed. */
interface Checked {
  name: string;
  version: string;
  /** The module's folder under lf-modules/, where the process runs. */
  dir: string;
  entry: InstallEntry;
  script: string;
  args: readonly string[];
  /** What the entry declares, each once, in the order given. */
  capabilities: readonly string[];
}

const refused = (code: InstalledRefusalCode, text: string) => new InstalledModuleRefused({ code, text });

/** The checks of the tool's start, in its order (`NodeStart::entry`, then `NodeStart::node`), but for this machine's install record. */
async function checkedStart(start: NodeModuleStart): Promise<Checked> {
  const project = resolve(start.project);
  const modulesFolder = join(project, MODULES_FOLDER);
  const lock = readLock(await readLockBytes({ project, modulesFolder }));
  const locked = lock.modules.find((module) => module.name === start.name);
  if (locked === undefined) throw refused('MODULE_NOT_INSTALLED', `lf.lock holds no entry for ${shown(start.name)}. Run listen-fire install to fetch it.`);
  const { name, version } = locked;
  if (locked.runs !== 'node') {
    throw refused('MODULE_KIND_NOT_INSTALLABLE', `${name} ${version} is not a Node module (runs: ${locked.runs}). startInstalledNodeModule starts a module lf.lock pins with node:; load it with loadInstalledModules.`);
  }
  if (locked.role !== undefined) {
    throw refused(
      'MODULE_ROLE_NOT_SUPPORTED',
      `${name} ${version} fills the ${locked.role} role. startInstalledNodeModule starts a Node adapter; give the ${locked.role} part to createEmbeddedHost as an object of your own.`,
    );
  }
  const pin = locked.node;
  const [scope, bare] = moduleFolder(locked.module);
  const chain = [MODULES_FOLDER, `${MODULES_FOLDER}/${scope}`, `${MODULES_FOLDER}/${scope}/${bare}`];
  const dir = join(project, chain[2]);
  const notInstalledHere = (why: string) => refused('NODE_MODULE_NOT_INSTALLED_HERE', `${name} ${version} was not started: ${why}. Run listen-fire install to place it again.`);
  const unreadable = (why: string) => refused('NODE_MODULE_START_UNREADABLE', `${why}. ${name} ${version} was not started.`);
  const outside = (what: string, real: string, inside: string) => refused('NODE_MODULE_START_OUTSIDE', `${what} leads to ${real}, outside ${inside}. ${name} was not started.`);

  // Node looks for a name the module's own tree lacks in every folder above it; nothing listen-fire does puts a
  // `node_modules` in lf-modules/ or the scope folder, so one there is refused, whatever it is.
  for (const above of chain.slice(0, -1).reverse()) {
    const entry = `${above}/node_modules`;
    if ((await lstat(join(project, entry)).catch(() => undefined)) !== undefined) {
      throw refused(
        'NODE_MODULE_LOOKUP_ABOVE',
        `${entry} is there, and nothing listen-fire does puts it there: Node would look in it for any package ${name}'s own tree lacks. It was not started. Remove ${entry}, then run the command again.`,
      );
    }
  }
  await placedAsLocked({ locked, pin, dir, notInstalledHere });

  for (const path of chain) {
    const found = await lstat(join(project, path)).catch(() => undefined);
    if (found === undefined) break;
    if (found.isSymbolicLink()) {
      throw refused('MODULE_FOLDER_LINKED', `${path} is a link. @listen-fire/embed reads modules only in real folders under lf-modules/. Remove the link, then run listen-fire install.`);
    }
  }
  const folder = await realpath(dir).catch((error: unknown) => {
    throw notInstalledHere(`${MODULES_FOLDER}/${name} cannot be read (${systemError(error)})`);
  });
  const packageFolder = join(folder, 'node_modules', pin.package);
  const shownPackage = `${MODULES_FOLDER}/${name}/node_modules/${pin.package}`;
  const realPackage = await realpath(packageFolder).catch((error: unknown) => {
    throw notInstalledHere(`${shownPackage} cannot be read (${systemError(error)})`);
  });
  if (realPackage !== packageFolder) throw outside(shownPackage, realPackage, 'the folder of the module');
  const shownEntry = `${shownPackage}/${pin.start}`;
  const realEntry = await realpath(join(packageFolder, pin.start)).catch((error: unknown) => {
    throw unreadable(`${shownEntry} cannot be read (${systemError(error)})`);
  });
  if (!(within(realEntry, packageFolder) && (await isFile(realEntry)))) throw outside(shownEntry, realEntry, "its package's folder");
  const entry = await readInstallEntry(realEntry).catch((why: unknown) => {
    throw unreadable(shown(why instanceof Error ? why.message : String(why)));
  });

  // An install entry of any other kind than `core` names no slot (`readInstallEntry` refuses it), so a slot is the only
  // way an entry that is no adapter or plugin reaches here.
  if (entry.kind === 'core' && entry.slot !== undefined) {
    throw refused('NODE_MODULE_ROLE_DIFFERS', `${shownEntry} says it fills the ${entry.slot} role, and lf.lock holds ${name} as an adapter or a plugin. It was not started.`);
  }
  if (entry.kind === 'plugin') {
    throw refused('MODULE_KIND_NOT_INSTALLABLE', `${shownEntry} says it is a plugin. startInstalledNodeModule starts a Node adapter; ${name} was not started.`);
  }
  const capabilities = declaredCapabilities(name, entry.capabilities);
  if (capabilities.includes('connect')) {
    throw refused('MODULE_CAPABILITY_NOT_LENT', `${name} declares the capability connect, which listen-fire lends only to a module that fills a role.`);
  }
  if (capabilities.includes('files')) throw notServed(name, 'files (lf.capabilities)');
  const [program, script, ...args] = entry.command ?? [];
  if (program === undefined || script === undefined) throw unreadable(`${shownEntry} gives no \`command\` of the form [node, <a file in the package>, ...]`);
  if (program !== 'node' || script.startsWith('-')) throw unreadable(`${shownEntry} gives the command [${shown(program)}, ${shown(script)}, ...], not [node, <a file in the package>, ...]`);
  const realScript = await realpath(join(folder, script)).catch((error: unknown) => {
    throw unreadable(`${shownEntry} starts ${shown(script)}, which cannot be read (${systemError(error)})`);
  });
  if (!(within(realScript, packageFolder) && (await isFile(realScript)))) throw outside(shown(script), realScript, "its package's folder");
  const set = Object.keys(entry.env).find((key) => !maySet(key));
  if (set !== undefined) {
    throw refused(
      'NODE_MODULE_ENV_REFUSED',
      `${shownEntry} sets ${shown(set)} in \`env\`: a Node module's install entry may not set, comparing names in ASCII upper case (a letter outside ASCII is simply another name), a name that begins NODE_, LD_, DYLD_ or npm_config_, nor HOME, PATH, OPENSSL_CONF, MODULE_TOKEN, PORT, MODULE_SOCKET, LF_EXIT_WITH_PARENT, LF_HOST_URL or LF_HOST_TOKEN. ${name} was not started.`,
    );
  }
  if (!admitsNode(pin.engines, process.versions.node)) {
    throw refused(
      'NODE_MODULE_NODE_MISSING',
      `${name} ${version} runs on node ${pin.engines}, and this process runs v${process.versions.node}, older than that range admits. It was not started. Run the product on a newer node.`,
    );
  }
  return { name, version, dir, entry, script: realScript, args, capabilities };
}

/** npm's record of the tree in the folder still names the locked version and integrity of the package. */
async function placedAsLocked(input: {
  locked: LockedModule;
  pin: { package: string; integrity: string };
  dir: string;
  notInstalledHere: (why: string) => InstalledModuleRefused;
}): Promise<void> {
  const { locked, pin, dir, notInstalledHere } = input;
  const shownRecord = `${MODULES_FOLDER}/${locked.name}/${PLACED_RECORD}`;
  let placed: unknown;
  try {
    placed = JSON.parse(await readFile(join(dir, PLACED_RECORD), 'utf8'));
  } catch (error) {
    throw notInstalledHere(`${shownRecord} cannot be read (${systemError(error)})`);
  }
  const entry = fieldOf(fieldOf(placed, 'packages'), `node_modules/${pin.package}`);
  const said = (field: string): string | undefined => {
    const value = fieldOf(entry, field);
    return typeof value === 'string' ? value : undefined;
  };
  const integrity = said('integrity');
  const version = said('version');
  if (integrity !== pin.integrity || version !== locked.version) {
    throw notInstalledHere(
      `${shownRecord} names ${pin.package}@${version === undefined ? 'no version' : shown(version)} with integrity ${integrity === undefined ? 'none' : shown(integrity)}, and lf.lock pins ${pin.package}@${locked.version} with integrity ${pin.integrity}`,
    );
  }
}

/** The install entry as the tool's settings file reader reads it (`read_settings_file`): its fields, then its rules. */
async function readInstallEntry(file: string): Promise<InstallEntry> {
  const text = await readFile(file, 'utf8');
  let read: unknown;
  try {
    read = parseYaml(text);
  } catch (error) {
    throw new Error(`${file}: ${error instanceof Error ? error.message : String(error)}`);
  }
  const issue = (why: string) => new Error(`${file}: ${why}`);
  if (read === null || typeof read !== 'object' || Array.isArray(read)) throw issue('the install entry is not a mapping of fields');
  const field = (key: string): unknown => Reflect.get(read, key);
  const textField = (key: string): string | undefined => {
    const value = field(key);
    if (value === undefined || value === null) return undefined;
    if (typeof value !== 'string') throw issue(`${key}: expected a string`);
    return value;
  };
  const texts = (key: string): readonly string[] | undefined => {
    const value = field(key);
    if (value === undefined || value === null) return undefined;
    if (!Array.isArray(value) || !value.every((item): item is string => typeof item === 'string')) throw issue(`${key}: expected a list of strings`);
    return value;
  };
  const parts = (key: string): ((part: string) => string) | undefined => {
    const value = field(key);
    if (value === undefined || value === null) return undefined;
    if (typeof value !== 'object' || Array.isArray(value)) throw issue(`${key}: expected a mapping`);
    return (part) => {
      const found: unknown = Reflect.get(value, part);
      if (typeof found !== 'string') throw issue(`${key}.${part}: expected a string`);
      return found;
    };
  };
  const auth = parts('auth');
  const webhook = parts('webhook');
  const name = textField('name');
  if (name === undefined) throw issue('missing field `name`');
  const env: Record<string, string> = {};
  const envField = field('env');
  if (envField !== undefined && envField !== null) {
    if (typeof envField !== 'object' || Array.isArray(envField)) throw issue('env: expected a mapping of names to strings');
    for (const [key, value] of Object.entries(envField)) {
      if (typeof value !== 'string') throw issue(`env.${key}: expected a string`);
      env[key] = value;
    }
  }
  const protocol = field('protocol') ?? 2;
  const settings = field('settings') ?? [];
  if (!Array.isArray(settings)) throw issue('settings: expected a list');
  const entry: InstallEntry = {
    name,
    kind: textField('kind') ?? 'adapter',
    protocol: typeof protocol === 'number' ? protocol : Number.NaN,
    command: texts('command'),
    url: textField('url'),
    module: textField('module'),
    component: textField('component'),
    auth: auth === undefined ? undefined : { kind: auth('kind'), field: auth('field') },
    webhook: webhook === undefined ? undefined : { signature: webhook('signature') },
    env,
    slot: textField('slot'),
    settings,
    capabilities: texts('capabilities') ?? [],
  };
  const rule = entryRuleBroken(entry);
  if (rule !== undefined) throw issue(rule);
  return entry;
}

/** The rules of the tool's `validate` that an installed adapter's entry can break; the reason, or undefined. */
function entryRuleBroken(entry: InstallEntry): string | undefined {
  if (entry.name === '') return 'name: Too small: expected string to have >=1 characters';
  if (entry.name.trim() !== entry.name) return `name: "${shown(entry.name)}" has white space at its start or end`;
  if (entry.name.includes('|')) {
    return `name: "${shown(entry.name)}" holds "|", which may not be in a name, because the name begins every rate limit key and the bar separates the parts of a key: rename the external`;
  }
  if (entry.name.includes('=')) return `name: "${shown(entry.name)}" holds "=", which only a module that fills a role is written with`;
  if (!KINDS.some((kind) => kind === entry.kind)) return `kind: expected "adapter", "plugin" or "core", got "${entry.kind}"`;
  if (entry.kind === 'core') {
    if (!CORE_SLOTS.some((slot) => slot === entry.slot)) return `slot: a core module names the slot it fills (${CORE_SLOTS.join(', ')})`;
    if (entry.command === undefined && entry.url === undefined) {
      return 'command: a core module is started by its `command` and spoken to over adapter protocol 2\'s HTTP, or reached at its `url` (a remote module)';
    }
  } else if (entry.slot !== undefined || entry.settings.length > 0) {
    return "slot and settings are a core module's (`kind: core`); an adapter declares its settings in its manifest answer";
  }
  if (entry.protocol !== 2) return 'protocol: expected 2';
  if (entry.command !== undefined && entry.command.length === 0) return 'command: expected at least one item';
  if (entry.auth !== undefined && entry.auth.kind !== 'bearer') return 'auth.kind: expected "bearer"';
  if (entry.webhook !== undefined && entry.webhook.signature !== 'hmac-sha256') return 'webhook.signature: expected "hmac-sha256"';
  const reaches = [entry.command, entry.url, entry.module, entry.component].filter((reach) => reach !== undefined).length;
  if (reaches !== 1) return 'an external needs exactly one of `command`, `url`, `module` or `component`';
  return undefined;
}

/** listen-fire serves a started Node module the files it moves, its poll and its periodic tasks; a Node product does
 *  not yet, so a module that declares one is refused at its start, naming it, rather than at the first call that needs it. */
function notServed(name: string, what: string): InstalledModuleRefused {
  return refused('NODE_MODULE_NOT_SERVED', `${name} declares ${what}, which @listen-fire/embed does not yet serve to a Node module it starts. It was not started.`);
}

/** What the manifest declares that a Node product does not yet serve, refused once it is read. */
function refuseUnserved(input: { name: string; manifest: RemoteManifest }): void {
  const { name, manifest } = input;
  if (manifest.declaresPoll === true) throw notServed(name, 'a poll (poll)');
  const periodic = manifest.periodicNames ?? [];
  if (periodic.length > 0) throw notServed(name, `periodic tasks (periodic: ${periodic.join(', ')})`);
}

/** The capabilities listen-fire lends (crates/lf/src/capabilities.rs `declared_names`), in its order. */
const LENT = ['state', 'connect', 'models', 'files'] as const;

function declaredCapabilities(name: string, names: readonly string[]): readonly string[] {
  const declared: string[] = [];
  for (const capability of names) {
    if (!LENT.some((lent) => lent === capability)) {
      throw refused('MODULE_CAPABILITY_NOT_LENT', `${name}: lf.capabilities names "${capability}", which this listen-fire does not lend (it lends: ${LENT.join(', ')})`);
    }
    if (!declared.includes(capability)) declared.push(capability);
  }
  return declared;
}

/** The names an install entry may not set in the process's environment, compared in ASCII upper case: these prefixes,
 *  and these names (the start gives the process the last seven itself). */
const REFUSED_PREFIXES = ['NODE_', 'LD_', 'DYLD_', 'NPM_CONFIG_'];
const REFUSED_NAMES = ['HOME', 'PATH', 'OPENSSL_CONF', 'MODULE_TOKEN', 'PORT', 'MODULE_SOCKET', 'LF_EXIT_WITH_PARENT', 'LF_HOST_URL', 'LF_HOST_TOKEN'];

/** Upper case in ASCII only, as the tool compares: a letter outside ASCII makes another name. */
function maySet(name: string): boolean {
  const upper = name.replace(/[a-z]/g, (letter) => letter.toUpperCase());
  return !(REFUSED_PREFIXES.some((prefix) => upper.startsWith(prefix)) || REFUSED_NAMES.includes(upper));
}

interface NodeVersion {
  numbers: readonly [number, number, number];
  pre: string | undefined;
}

function compareNumbers(a: readonly number[], b: readonly number[]): number {
  for (let at = 0; at < 3; at++) {
    const differs = (a[at] ?? 0) - (b[at] ?? 0);
    if (differs !== 0) return differs;
  }
  return 0;
}

/** Whether this Node is at or above the lowest version some alternative of `engines` names, as the tool reads a
 *  range (crates/lf/src/node_module.rs `Engines`): an upper limit never refuses a newer Node, and an alternative with
 *  no lower bound admits every one. lf.lock's reader has already held the range to comparators that carry an operator. */
function admitsNode(engines: string, running: string): boolean {
  const node = versionOf(running);
  if (node === undefined) return false;
  return engines.split('||').some((alternative) => {
    let floor: { version: NodeVersion; above: boolean } | undefined;
    for (const comparator of alternative.split(/\s+/).filter((piece) => piece !== '')) {
      const lower = floorOf(comparator);
      if (lower === undefined) continue;
      const higher = floor === undefined || compareNumbers(lower.version.numbers, floor.version.numbers) > 0 || (compareNumbers(lower.version.numbers, floor.version.numbers) === 0 && lower.above && !floor.above);
      if (higher) floor = lower;
    }
    if (floor === undefined) return true;
    const byNumbers = compareNumbers(node.numbers, floor.version.numbers);
    if (byNumbers !== 0) return byNumbers > 0;
    // The floor's own numbers: a release is above a pre-release of them, and a pre-release of the floor's own release is below it.
    if (floor.above) return floor.version.pre !== undefined && node.pre === undefined;
    return node.pre === undefined || (floor.version.pre !== undefined && node.pre >= floor.version.pre);
  });
}

/** The lower bound one comparator sets, or undefined for one that sets none (`<`, `<=`). */
function floorOf(comparator: string): { version: NodeVersion; above: boolean } | undefined {
  const match = /^(>=|<=|>|<|=|\^|~)(\d+)(?:\.(\d+))?(?:\.(\d+))?(?:-([0-9A-Za-z.-]+))?/.exec(comparator);
  if (match === null) return undefined;
  const [, operator, major, minor, patch, pre] = match;
  if (operator === '<' || operator === '<=') return undefined;
  const numbers: [number, number, number] = [Number(major), Number(minor ?? 0), Number(patch ?? 0)];
  if (operator === '>') {
    if (patch !== undefined) return { version: { numbers, pre }, above: true };
    if (minor !== undefined) return { version: { numbers: [numbers[0], numbers[1] + 1, 0], pre: undefined }, above: false };
    return { version: { numbers: [numbers[0] + 1, 0, 0], pre: undefined }, above: false };
  }
  return { version: { numbers, pre }, above: false };
}

function versionOf(text: string): NodeVersion | undefined {
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?/.exec(text);
  if (match === null) return undefined;
  return { numbers: [Number(match[1]), Number(match[2]), Number(match[3])], pre: match[4] };
}

// ── The process ────────────────────────────────────────────────────────────

interface Running {
  port: number;
  moduleToken: string;
  stop(): Promise<void>;
  /** How it ended, once it ended on its own (not by `stop`); undefined while it runs. */
  ended(): string | undefined;
}

/** Every process a start made that has not ended: ended with this one, as the tool's child is when it exits. */
const live = new Set<ChildProcess>();
let endsWithThisProcess = false;

/** Run the checked command and learn its port from its `listening <port>` line. */
async function launched(input: { checked: Checked; hostUrl: string | undefined; startTimeoutMs: number }): Promise<Running> {
  const { checked, hostUrl, startTimeoutMs } = input;
  const { name, version } = checked;
  const hostToken = randomBytes(24).toString('hex');
  const moduleToken = randomBytes(24).toString('hex');
  const held = randomBytes(12).toString('hex');
  holders.set(held, { digest: digestOf(`Bearer ${hostToken}`), holder: { name, capabilities: checked.capabilities } });
  const env: Record<string, string> = {
    PORT: '0',
    PATH: process.env.PATH ?? '',
    // A module whose install entry names `auth` is sent its connection's secret as the bearer, as the tool sends it, and
    // is given no token to require; any other is given one and sent it.
    ...(checked.entry.auth === undefined ? { MODULE_TOKEN: moduleToken } : {}),
    ...(hostUrl !== undefined ? { LF_HOST_URL: hostUrl } : {}),
    LF_HOST_TOKEN: hostToken,
    ...checked.entry.env,
    LF_EXIT_WITH_PARENT: '1',
  };
  // This process holds its input: its end closing tells a module that watches it that the product is gone.
  const child = spawn(process.execPath, [checked.script, ...checked.args], { cwd: checked.dir, env, stdio: ['pipe', 'pipe', 'pipe'] });
  live.add(child);
  // Its input is only held, never written: a pipe it closed early is no failure of the start.
  child.stdin.on('error', () => {});
  if (!endsWithThisProcess) {
    endsWithThisProcess = true;
    process.once('exit', () => {
      for (const each of live) each.kill('SIGKILL');
    });
  }
  const closed = new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((done) => {
    const end = (code: number | null, signal: NodeJS.Signals | null) => {
      live.delete(child);
      holders.delete(held);
      done({ code, signal });
    };
    child.once('close', end);
    // A process that could not be started at all (no pid) closes nothing: its failure is its end.
    child.once('error', () => child.pid === undefined && end(null, null));
  });
  // Its token is held by nobody from the moment it is seen to have ended.
  child.once('exit', () => holders.delete(held));
  let stopping = false;
  const stop = async (): Promise<void> => {
    stopping = true;
    holders.delete(held);
    if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
    await closed;
  };
  const ended = (): string | undefined => {
    if (stopping) return undefined;
    if (child.exitCode !== null) return `code ${child.exitCode}`;
    if (child.signalCode !== null) return `signal ${child.signalCode}`;
    return undefined;
  };
  const lastLines: string[] = [];
  createInterface({ input: child.stderr }).on('line', (line) => {
    process.stderr.write(`${line}\n`);
    lastLines.push(line);
    if (lastLines.length > LAST_LINES) lastLines.shift();
  });
  // Every line it prints is read, so a full pipe never blocks it; the first `listening <port>` says where it answers.
  let heard: (port: number) => void = () => {};
  const listening = new Promise<number>((done) => (heard = done));
  createInterface({ input: child.stdout }).on('line', (line) => {
    const port = portOf(line);
    if (port !== undefined) heard(port);
  });
  const failed = (text: string) => refused('NODE_MODULE_START_FAILED', text);
  let timer: NodeJS.Timeout | undefined;
  const outcome = await Promise.race([
    listening.then((port) => ({ kind: 'listening' as const, port })),
    closed.then((ended) => ({ kind: 'ended' as const, ...ended })),
    new Promise<{ kind: 'spawn failed'; error: Error }>((done) => child.once('error', (error) => done({ kind: 'spawn failed', error }))),
    new Promise<{ kind: 'timed out' }>((done) => (timer = setTimeout(() => done({ kind: 'timed out' }), startTimeoutMs))),
  ]);
  clearTimeout(timer);
  switch (outcome.kind) {
    case 'listening':
      return { port: outcome.port, moduleToken, stop, ended };
    case 'ended': {
      const how = outcome.code !== null ? `code ${outcome.code}` : `signal ${outcome.signal ?? 'unknown'}`;
      const said = lastLines.length > 0 ? `: ${lastLines.join('\n')}` : ', and wrote no error output';
      throw failed(`${name} ${version} ended with ${how} before it said where it listens${said}`);
    }
    case 'spawn failed':
      await stop();
      throw failed(`${name} ${version} could not be started (${systemError(outcome.error)})`);
    case 'timed out':
      await stop();
      throw failed(`${name} ${version} did not say where it listens within ${startTimeoutMs} ms, and was stopped`);
    default:
      return outcome satisfies never;
  }
}

/** `listening <port>`, as the tool reads it (crates/lf/src/module_transport.rs `listening_address`); a socket path is not read here. */
function portOf(line: string): number | undefined {
  const match = /^listening (\d+)/.exec(line);
  if (match === null) return undefined;
  const port = Number(match[1]);
  return port <= 65_535 ? port : undefined;
}

// ── The module, called over the wire ───────────────────────────────────────

/** The definition a host loads: each connection's calls go to the process over adapter protocol 2, with the module's
 *  token as the bearer (or, for an install entry that names `auth`, the connection's secret in that field), the
 *  connection's tenant as the team and its credential in the request. */
function remoteDefinition(input: {
  name: string;
  lease: () => Promise<Running>;
  manifest: RemoteManifest;
  authField: string | undefined;
  callDeadlineMs?: number;
}): AdapterModuleDefinition<LentFiles> {
  const { name, lease, manifest, authField } = input;
  const declared = manifest.credentials ?? [];
  // An install entry's `auth` makes the module need a credential that holds its field, as the tool's catalog does for
  // it (crates/lf/src/catalog.rs `connections_of`), when its manifest declares none of its own.
  const credentials: WireCredentialDeclarationShape[] =
    declared.length === 0 && authField !== undefined ? [{ name: AUTH_CREDENTIAL, kind: 'static', fields: [{ name: authField }] }] : [...declared];
  const adapterManifest: AdapterManifest = {
    adapterType: manifest.adapterType,
    // The wire carries no display name: a module served as a process is shown by its type.
    displayName: manifest.adapterType,
    supportedTriggers: manifest.supportedTriggers,
    methods: manifest.methods,
    ...(credentials.length > 0 ? { declaredCredentials: credentials.map((credential) => credential.name) } : {}),
  };
  return {
    kind: 'adapter',
    name,
    manifest: adapterManifest,
    credentials,
    ...(manifest.limits !== undefined ? { limits: manifest.limits } : {}),
    ...(manifest.settings !== undefined ? { settings: manifest.settings } : {}),
    create: (ctx) => {
      const credentialsId = ctx.config.credentialRef ?? `${ctx.config.tenant}:${name}`;
      const sent = declared[0];
      const settings = connectionSettings({ name, manifest, given: ctx.config.constructionArgs });
      // Each attempt goes to the process running now, with its own token, or the connection's secret in the field
      // the install entry's `auth` names.
      const reach = async <T>(call: (at: { baseUrl: string; secret: string }) => Promise<T>): Promise<T> => {
        const running = await lease();
        const secret = authField !== undefined ? await bearerOf({ name, credential: ctx.credential, field: authField }) : running.moduleToken;
        return call({ baseUrl: baseUrlOf(running), secret });
      };
      const adapter: Adapter = createRemoteAdapter({
        config: {
          adapterType: manifest.adapterType,
          teamId: ctx.config.tenant,
          // Every call is sent where `reach` says; this address only names the module's channel, which is loopback.
          baseUrl: 'http://127.0.0.1/',
          authStrategy: { kind: 'bearer' },
          credentialsId,
          ...(input.callDeadlineMs !== undefined ? { callDeadlineMs: input.callDeadlineMs } : {}),
          ...(Object.keys(settings).length > 0 ? { settings } : {}),
        },
        secret: '',
        reach,
        cacheScopeId: credentialsId,
        manifest,
        documents: noDocuments(name),
        ...(sent !== undefined ? { credential: { name: sent.name, ref: credentialsId, secrets: familyOver(ctx.credential) } } : {}),
      });
      // The kit reads what a module offers from the methods its object holds, and the remote adapter holds every
      // method the protocol has: one the module's manifest does not advertise goes, as the remote adapter's factory
      // removes its optional ones. The manifest read here carries no `poll` or `periodic` declaration, so the
      // definition declares neither, and those two go whatever it advertises.
      const advertised = new Set(manifest.methods);
      for (const method of adapterProtocolMethods(adapter)) if (!advertised.has(method)) Reflect.set(adapter, method, undefined);
      for (const method of ['poll', 'runPeriodic', ...(advertised.has('refreshCredential') ? [] : ['refreshCredential'])]) Reflect.set(adapter, method, undefined);
      return adapter;
    },
  };
}

/** A connection's settings as listen-fire takes an install's (`crates/lf/src/connect.rs` `Given::unknown_settings`, and
 *  `Interview::finish` for one a module needs): each a text the module declares as a setting or an entry position;
 *  every setting it does not mark optional given. Anything else is refused by name before a call is sent. */
function connectionSettings(input: { name: string; manifest: RemoteManifest; given: Readonly<Record<string, unknown>> }): Readonly<Record<string, string>> {
  const { name, manifest, given } = input;
  const declared = manifest.settings ?? [];
  const known = [...declared.map((setting) => setting.name), ...(manifest.positionArgNames ?? [])];
  const settings: Record<string, string> = {};
  for (const [setting, value] of Object.entries(given)) {
    if (!known.includes(setting)) {
      throw new Error(known.length === 0 ? `setting ${shown(setting)}: ${name} declares no settings` : `setting ${shown(setting)}: ${name} has no such setting (it has: ${known.join(', ')})`);
    }
    if (typeof value !== 'string') throw new TypeError(`setting ${shown(setting)}: expected text, got ${value === null ? 'null' : typeof value}`);
    settings[setting] = value;
  }
  const missing = declared.find((setting) => setting.optional !== true && settings[setting.name] === undefined);
  if (missing !== undefined) {
    const label = missing.label === undefined ? '' : ` (${missing.label})`;
    throw new Error(`${name} needs the setting ${missing.name}${label}, which this connection does not give: give it in the constructionArgs that moduleHost answers for the connection`);
  }
  return settings;
}

/** The name of the credential an install entry's `auth` makes a module need. */
const AUTH_CREDENTIAL = 'secret';

/** The connection's secret in the field an install entry's `auth` names (crates/lf/src/credential_calls.rs `bearer_of`). */
async function bearerOf(input: { name: string; credential: ModuleCredential; field: string }): Promise<string> {
  const value = (await input.credential.fields())[input.field];
  if (typeof value !== 'string') throw new Error(`credential "${input.credential.name}" has no "${input.field}" field, which external "${input.name}" sends`);
  return value;
}

/** The connection's credential as the remote adapter reads and writes it: through the context the host lent, which
 *  refreshes it as the host's own credential is refreshed. */
function familyOver(credential: ModuleCredential): SecretsFamily {
  const recordOf = (fields: SecretFields): SecretRecord => ({ fields, version: contentVersion(fields) });
  const stored = async (fields: SecretFields): Promise<SecretRecord> => {
    await credential.update(fields);
    return recordOf(await credential.fields());
  };
  return {
    resolve: async () => recordOf(await credential.fields()),
    writeBack: (_ref, fields) => stored(fields),
    update: (_ref, fields) => stored(fields),
    // The host's own refresh when it holds one (an OAuth 2 or jwtBearer credential), else the module's.
    refresh: async (_ref, { refresher }) => {
      if (credential.refresh !== undefined) return recordOf(await credential.refresh());
      return stored(await refresher(recordOf(await credential.fields())));
    },
  };
}

/** A product's files do not reach a module run as a process yet: a call that carries or answers one is refused by name. */
function noDocuments(name: string): DocumentStore {
  const refuse = (): never => {
    throw new Error(`${name} runs as a Node process, and @listen-fire/embed passes it no files yet`);
  };
  return { put: async () => refuse(), owns: async () => refuse(), open: async () => refuse(), expose: async () => refuse() };
}

// ── Small readings ─────────────────────────────────────────────────────────

function digestOf(text: string): Buffer {
  return createHash('sha256').update(text).digest();
}

function within(path: string, folder: string): boolean {
  return path === folder || path.startsWith(folder + sep);
}

async function isFile(path: string): Promise<boolean> {
  return (await lstat(path).catch(() => undefined))?.isFile() === true;
}

function fieldOf(value: unknown, key: string): unknown {
  return value !== null && typeof value === 'object' && !Array.isArray(value) ? Reflect.get(value, key) : undefined;
}

/** Node's text for a failed call, without the path it ends with. */
function systemError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return shown(message.split(', ')[0] ?? message);
}
