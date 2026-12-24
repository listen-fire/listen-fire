// Reading a project's `lf.lock` by docs/contracts/module-lock.md, the second
// reader beside listen-fire's own. What this reader decides is pinned by the
// shared cases in `@listen-fire/engine-contracts` (conformance/module-lock.json),
// which both readers run. Numbers are kept as the text they were written in:
// the contract judges and compares them by their digits, and a whole number
// may be above what a JavaScript number holds exactly.

import { CORE_SLOTS, MODULE_LOCK_VERSION, type WireCoreSlotShape } from 'engine-contracts';
import { addressFieldRefusal } from 'module-kit/lent_address';

export type InstalledRefusalCode =
  | 'MODULES_FOLDER_INVALID'
  | 'LOCK_MISSING'
  | 'LOCK_UNREADABLE'
  | 'LOCK_FORMAT_UNKNOWN'
  | 'LOCK_FIELD_UNKNOWN'
  | 'MODULE_FOLDER_LINKED'
  | 'MODULE_NOT_INSTALLED'
  | 'MODULE_NAME_INVALID'
  | 'MODULE_NOT_READABLE'
  | 'MODULE_MANIFEST_MISMATCH'
  | 'MODULE_KIND_NOT_INSTALLABLE'
  | 'MODULE_ROLE_NOT_SUPPORTED'
  | 'MODELS_ROLE_EMPTY'
  | 'MODULE_PROTOCOL_UNSPOKEN'
  | 'MODULE_CHECKSUM_MISMATCH'
  | 'MODULE_CAPABILITY_NOT_LENT'
  | 'NODE_MODULE_NOT_INSTALLED_HERE'
  | 'NODE_MODULE_LOOKUP_ABOVE'
  | 'NODE_MODULE_START_OUTSIDE'
  | 'NODE_MODULE_START_UNREADABLE'
  | 'NODE_MODULE_ROLE_DIFFERS'
  | 'NODE_MODULE_ENV_REFUSED'
  | 'NODE_MODULE_NODE_MISSING'
  | 'NODE_MODULE_START_FAILED'
  | 'NODE_MODULE_NOT_SERVED';

export class InstalledModuleRefused extends Error {
  readonly code: InstalledRefusalCode;

  constructor(refusal: { code: InstalledRefusalCode; text: string }) {
    super(`${refusal.text} (${refusal.code})`);
    this.name = 'InstalledModuleRefused';
    this.code = refusal.code;
  }
}

export type JsonValue =
  | { kind: 'null' }
  | { kind: 'boolean'; value: boolean }
  | { kind: 'number'; text: string }
  | { kind: 'string'; value: string }
  | { kind: 'array'; items: readonly JsonValue[] }
  | { kind: 'object'; fields: ReadonlyMap<string, JsonValue> };

type ModuleKind = 'component' | 'remote' | 'mcp';

interface ManifestRead {
  /** The manifest whole, unknown fields kept, to compare with `lf-module.json`. */
  value: JsonValue;
  /** The digits of `protocolMinor`, `0` when absent. */
  protocolMinor: string;
  reaches: readonly string[];
  /** The module's sentence of why it cannot name the hosts it reaches; null when it names them all. */
  reachesAnyHost: string | null;
  /** The credential field whose address its calls are lent (`addressField`); null when it names none. */
  addressField: string | null;
  /** What a component declares it is lent, each once, in the order given; none for any other kind. */
  capabilities: readonly string[];
}

/** What `readManifest` has guaranteed, by kind: a component or remote manifest
 *  states its protocol; an `mcp` one may not, and reaches no host. */
type ManifestByKind =
  | { runs: 'component' | 'remote'; manifest: ManifestRead & { protocol: string } }
  | { runs: 'mcp'; manifest: ManifestRead & { protocol?: string } };

interface LockedFields {
  name: string;
  role: WireCoreSlotShape | undefined;
  module: ModuleName;
  version: string;
  range: string;
  /** Added by name through the modules list; `false` when the entry says nothing. */
  listed: boolean;
}

/** What a Node entry pins: the npm package and its file's checksum, never a registry entry. */
interface NodePin {
  package: string;
  start: string;
  integrity: string;
  engines: string;
}

/** Told apart by the module's kind: a component entry has its checksum, a Node entry has no manifest. */
export type LockedModule = LockedFields &
  (
    | { runs: 'component'; source: string; digest: string; checksum: string; manifest: ManifestRead & { protocol: string } }
    | { runs: 'remote'; source: string; digest: string; checksum?: string; manifest: ManifestRead & { protocol: string } }
    | { runs: 'mcp'; source: string; digest: string; checksum?: string; manifest: ManifestRead & { protocol?: string } }
    | { runs: 'node'; node: NodePin }
  );

export interface Lock {
  /** In byte order of names. */
  modules: readonly LockedModule[];
}

const DEEPEST = 127;
const LARGEST_WHOLE = '18446744073709551615';
const CUT_AFTER = 120;

export class NotJson extends Error {}

/** UTF-8 text to JSON by the contract: the text is judged whole first (see
 *  `refuseFaultsOfTheText`); then the last of a repeated key counts, and only
 *  it is judged. */
export function parseJson(text: string): JsonValue {
  refuseFaultsOfTheText(text);
  const revived = new WeakSet<object>();
  const node = (value: JsonValue): JsonValue => {
    revived.add(value);
    return value;
  };
  const child = (value: unknown): JsonValue => {
    if (typeof value === 'object' && value !== null && isRevived(revived, value)) return value;
    throw new Error('JSON.parse handed the reviver a value it had not revived');
  };
  const reviver = (_key: string, value: unknown, context?: unknown): JsonValue => {
    if (value === null) return node({ kind: 'null' });
    if (typeof value === 'boolean') return node({ kind: 'boolean', value });
    if (typeof value === 'number') {
      if (!hasSource(context)) throw new Error('JSON.parse gave no source for a number');
      return node({ kind: 'number', text: context.source });
    }
    if (typeof value === 'string') return node({ kind: 'string', value });
    if (Array.isArray(value)) return node({ kind: 'array', items: value.map(child) });
    if (typeof value === 'object') {
      const fields = new Map<string, JsonValue>();
      for (const [key, field] of Object.entries(value)) fields.set(key, child(field));
      return node({ kind: 'object', fields });
    }
    throw new Error(`JSON.parse handed the reviver a ${typeof value}`);
  };
  let parsed: unknown;
  try {
    parsed = JSON.parse(text, reviver);
  } catch (error) {
    if (error instanceof SyntaxError) throw new NotJson(error.message);
    throw error;
  }
  return child(parsed);
}

function isRevived(revived: WeakSet<object>, value: object): value is JsonValue {
  return revived.has(value);
}

function hasSource(context: unknown): context is { source: string } {
  return typeof context === 'object' && context !== null && 'source' in context && typeof context.source === 'string';
}

// The contract's faults of the text, which refuse it whatever value counts.
// They are found here, in the raw text, because JSON.parse accepts each of
// them and its reviver never sees a value a repeated key replaces. Measured
// before parsing, too, so text nested 10,000 deep never reaches a parser that
// could exhaust the stack. The text was decoded strictly, so a lone surrogate
// can only come from an escape.
function refuseFaultsOfTheText(text: string): void {
  let depth = 0;
  let inString = false;
  let awaitingLow = false;
  const lone = () => new NotJson('it holds a \\u escape that is a surrogate without its pair');
  for (let at = 0; at < text.length; at++) {
    const character = text[at];
    if (inString) {
      if (character !== '\\') {
        if (awaitingLow) throw lone();
        if (character === '"') inString = false;
        continue;
      }
      const unit = text[at + 1] === 'u' ? escapedUnit(text.slice(at + 2, at + 6)) : undefined;
      const low = unit !== undefined && unit >= 0xdc00 && unit <= 0xdfff;
      if (awaitingLow !== low) throw lone();
      awaitingLow = !low && unit !== undefined && unit >= 0xd800 && unit <= 0xdbff;
      at += unit === undefined ? 1 : 5;
    } else if (character === '"') inString = true;
    else if (character === '[' || character === '{') {
      if (++depth > DEEPEST) throw new NotJson(`it is nested more than ${DEEPEST} levels deep`);
    } else if (character === ']' || character === '}') depth--;
    else if (character === '-' || (character >= '0' && character <= '9')) {
      let end = at + 1;
      while (end < text.length && /[0-9eE.+-]/.test(text[end])) end++;
      // A token that is not a number at all is JSON.parse's to refuse.
      const value = Number(text.slice(at, end));
      if (value === Infinity || value === -Infinity) throw new NotJson(`it holds ${shown(text.slice(at, end))}, a number too large to hold as a 64 bit float`);
      at = end - 1;
    }
  }
}

function escapedUnit(hex: string): number | undefined {
  return /^[0-9a-fA-F]{4}$/.test(hex) ? Number.parseInt(hex, 16) : undefined;
}

/** Numbers compare by their digits, so `2.0` is not `2`. */
export function sameJson(a: JsonValue, b: JsonValue): boolean {
  switch (a.kind) {
    case 'null':
      return b.kind === 'null';
    case 'boolean':
      return b.kind === 'boolean' && a.value === b.value;
    case 'number':
      return b.kind === 'number' && a.text === b.text;
    case 'string':
      return b.kind === 'string' && a.value === b.value;
    case 'array':
      return b.kind === 'array' && a.items.length === b.items.length && a.items.every((item, at) => sameJson(item, b.items[at]));
    case 'object': {
      if (b.kind !== 'object' || a.fields.size !== b.fields.size) return false;
      for (const [key, value] of a.fields) {
        const other = b.fields.get(key);
        if (other === undefined || !sameJson(value, other)) return false;
      }
      return true;
    }
    default:
      return unreachable(a);
  }
}

/** Byte order of the UTF-8 text, never the order of UTF-16 units or a locale. */
export function byteOrder(a: string, b: string): number {
  return Buffer.compare(Buffer.from(a, 'utf8'), Buffer.from(b, 'utf8'));
}

/** The contract's escape rule: text a host does not control, as a person may see it. */
export function shown(text: string): string {
  let kept = '';
  let counted = 0;
  for (const character of text) {
    if (counted === CUT_AFTER) return `${kept}…`;
    kept += escaped(character);
    counted++;
  }
  return kept;
}

function escaped(character: string): string {
  const point = character.codePointAt(0) ?? 0;
  return hidden(point) ? `\\u{${point.toString(16)}}` : character;
}

function hidden(point: number): boolean {
  return (
    point <= 0x1f ||
    (point >= 0x7f && point <= 0x9f) ||
    point === 0x61c ||
    (point >= 0x200b && point <= 0x200f) ||
    point === 0x2028 ||
    point === 0x2029 ||
    (point >= 0x202a && point <= 0x202e) ||
    (point >= 0x2060 && point <= 0x2064) ||
    (point >= 0x2066 && point <= 0x2069) ||
    point === 0xfeff
  );
}

function isWholeNumber(text: string): boolean {
  return /^(0|[1-9][0-9]*)$/.test(text) && fitsIn64Bits(text);
}

function fitsIn64Bits(digits: string): boolean {
  return digits.length < LARGEST_WHOLE.length || (digits.length === LARGEST_WHOLE.length && digits <= LARGEST_WHOLE);
}

export interface ModuleName {
  role: WireCoreSlotShape | undefined;
  scope: string;
  system: string;
}

const BUILTIN_SCOPE = 'builtin';
const NAME_PART = /^[a-z0-9](?:[a-z0-9._-]*[a-z0-9])?$/;

function isRole(word: string): word is WireCoreSlotShape {
  return CORE_SLOTS.some((slot) => slot === word);
}

/** `[role=]@scope/name`; the role comes only from the text before `=`. */
export function parseModuleName(text: string): ModuleName | undefined {
  const equals = text.indexOf('=');
  let role: WireCoreSlotShape | undefined;
  let name = text;
  if (equals >= 0) {
    const word = text.slice(0, equals);
    if (!isRole(word)) return undefined;
    role = word;
    name = text.slice(equals + 1);
  }
  if (!name.startsWith('@')) return undefined;
  const slash = name.indexOf('/');
  if (slash < 0) return undefined;
  const scope = name.slice(1, slash);
  const system = name.slice(slash + 1);
  return NAME_PART.test(scope) && NAME_PART.test(system) ? { role, scope, system } : undefined;
}

export function writtenName(name: ModuleName): string {
  const plain = `@${name.scope}/${name.system}`;
  return name.role === undefined ? plain : `${name.role}=${plain}`;
}

export function isInstallable(name: ModuleName): boolean {
  return name.scope !== BUILTIN_SCOPE;
}

/** The folder under `lf-modules/`: the role sits on the scope folder. */
export function moduleFolder(name: ModuleName): [scope: string, folder: string] {
  const scope = `@${name.scope}`;
  return [name.role === undefined ? scope : `${name.role}=${scope}`, name.system];
}

function reserved(written: string): string {
  return `${shown(written)} is under @builtin/, which is kept for the parts built into listen-fire. A module that is published, added or installed takes another scope`;
}

const SEMVER =
  /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-((?:0|[1-9][0-9]*|[0-9]*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9][0-9]*|[0-9]*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$/;

interface Version {
  major: string;
  minor: string;
  patch: string;
  prerelease: boolean;
}

function versionOf(text: string): Version | undefined {
  const match = SEMVER.exec(text);
  if (match === null) return undefined;
  const [, major, minor, patch, prerelease] = match;
  if (![major, minor, patch].every(fitsIn64Bits)) return undefined;
  return { major, minor, patch, prerelease: prerelease !== undefined };
}

type Range = { exactly: string } | { major: string; minor?: string };

function rangeOf(text: string): Range | undefined {
  if (versionOf(text) !== undefined) return { exactly: text };
  const match = /^(0|[1-9][0-9]*)(?:\.(0|[1-9][0-9]*))?$/.exec(text);
  if (match === null) return undefined;
  const [, major, minor] = match;
  if (!fitsIn64Bits(major) || (minor !== undefined && !fitsIn64Bits(minor))) return undefined;
  return minor === undefined ? { major } : { major, minor };
}

// Neither a version nor a range number has a leading zero, so equal digits are
// equal numbers.
function rangeHolds(range: Range, version: string): boolean {
  if ('exactly' in range) return range.exactly === version;
  const held = versionOf(version);
  if (held === undefined || held.prerelease) return false;
  return held.major === range.major && (range.minor === undefined || held.minor === range.minor);
}

function isRegistryAddress(text: string): boolean {
  const slash = text.indexOf('/');
  if (slash < 0) return false;
  const registry = text.slice(0, slash);
  const repository = text.slice(slash + 1);
  if (!repository.split('/').every((part) => /^[a-z0-9](?:[a-z0-9._-]*[a-z0-9])?$/.test(part))) return false;
  const loopback = registry.startsWith('[::1]');
  const host = loopback ? '[::1]' : registry.split(':')[0];
  const rest = registry.slice(host.length);
  if (rest !== '' && !/^:[0-9]+$/.test(rest)) return false;
  if (loopback) return true;
  const labels = host.split('.');
  if (!labels.every((label) => /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(label))) return false;
  return labels.length > 1 || rest !== '' || host === 'localhost';
}

function isSha256(text: string): boolean {
  return /^sha256:[0-9a-f]{64}$/.test(text);
}

function isHostName(text: string): boolean {
  if (text.length > 253) return false;
  return text.split('.').every((label) => label.length <= 63 && /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(label));
}

function kindOf(runs: string): ModuleKind | undefined {
  switch (runs) {
    case 'component':
    case 'remote':
    case 'mcp':
      return runs;
    default:
      return undefined;
  }
}

export function unreachable(value: never): never {
  throw new Error(`unreachable: ${JSON.stringify(value)}`);
}

/** `what` already shown: each quoted value is escaped on its own. */
export function lockUnreadable(what: string): InstalledModuleRefused {
  return new InstalledModuleRefused({
    code: 'LOCK_UNREADABLE',
    text: `lf.lock cannot be read: ${what}. Restore it from version control, then load the modules again.`,
  });
}

function fieldUnknown(field: string): InstalledModuleRefused {
  return new InstalledModuleRefused({
    code: 'LOCK_FIELD_UNKNOWN',
    text: `lf.lock has a field @listen-fire/embed does not know: ${field}. A newer listen-fire wrote it. Upgrade @listen-fire/embed, then load the modules again.`,
  });
}

function sortedFields(fields: ReadonlyMap<string, JsonValue>): [string, JsonValue][] {
  return [...fields].sort(([a], [b]) => byteOrder(a, b));
}

const TOP_FIELDS: ReadonlySet<string> = new Set(['lockVersion', 'modules']);
const ENTRY_FIELDS: ReadonlySet<string> = new Set(['checksum', 'digest', 'listed', 'manifest', 'node', 'range', 'source', 'version']);
const REGISTRY_FIELDS = ['checksum', 'digest', 'manifest', 'source'] as const;
const NODE_FIELDS: ReadonlySet<string> = new Set(['engines', 'integrity', 'package', 'start']);

/** Strict UTF-8, with a byte order mark kept in the text so that the JSON
 *  reader refuses it; undefined for bytes that are not UTF-8. */
export function utf8Text(bytes: Uint8Array): string | undefined {
  try {
    return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch (error) {
    // Only the decoder's refusal means "not UTF-8"; running out of memory, say, is not.
    if (errorCode(error) === 'ERR_ENCODING_INVALID_ENCODED_DATA') return undefined;
    throw error;
  }
}

/** Read by shape, not `instanceof`: Node's own errors may come from another
 *  realm than this module's `Error`. */
export function errorCode(error: unknown): string | undefined {
  return typeof error === 'object' && error !== null && 'code' in error && typeof error.code === 'string' ? error.code : undefined;
}

/** The order of checks is the contract's "The order of the reader's checks". */
export function readLock(bytes: Uint8Array): Lock {
  const text = utf8Text(bytes);
  if (text === undefined) throw lockUnreadable('it is not UTF-8 text');
  const { modules, holdsRoles } = readLockRoot(text);
  return { modules: sortedFields(modules).map(([name, entry]) => readLockEntry({ name, entry, holdsRoles, refusals: LOCK_REFUSALS })) };
}

/** The lock as text, down to its entries: the checks of the lock as a whole, which the folder path and a host that picks one entry share. */
export function readLockRoot(text: string): { modules: ReadonlyMap<string, JsonValue>; holdsRoles: boolean } {
  let root: JsonValue;
  try {
    root = parseJson(text);
  } catch (error) {
    if (error instanceof NotJson) throw lockUnreadable(`it is not JSON (${shown(error.message)})`);
    throw error;
  }
  if (root.kind !== 'object') throw lockUnreadable('it is not a JSON object');
  const lockVersion = root.fields.get('lockVersion');
  if (lockVersion?.kind !== 'number' || !isWholeNumber(lockVersion.text)) throw lockUnreadable('it has no whole number "lockVersion"');
  if (lockVersion.text !== '1' && lockVersion.text !== String(MODULE_LOCK_VERSION)) {
    throw new InstalledModuleRefused({
      code: 'LOCK_FORMAT_UNKNOWN',
      text: `lf.lock is lock format ${lockVersion.text}, which @listen-fire/embed cannot read (it reads formats 1 and 2). Upgrade @listen-fire/embed.`,
    });
  }
  const holdsRoles = lockVersion.text !== '1';
  for (const [field] of sortedFields(root.fields)) {
    if (!TOP_FIELDS.has(field)) throw fieldUnknown(shown(field));
  }
  const modules = root.fields.get('modules');
  if (modules?.kind !== 'object') throw lockUnreadable('it has no "modules" object');
  return { modules: modules.fields, holdsRoles };
}

/** The texts a refusal of one entry is worded in: the lock's own, or those of a host that holds the entry apart from the file. */
export interface EntryRefusals {
  unreadable(what: string): InstalledModuleRefused;
  fieldUnknown(field: string): InstalledModuleRefused;
}

const LOCK_REFUSALS: EntryRefusals = { unreadable: lockUnreadable, fieldUnknown };

export function readLockEntry(read: { name: string; entry: JsonValue; holdsRoles: boolean; refusals: EntryRefusals }): LockedModule {
  const { name, entry, refusals } = read;
  const { unreadable } = refusals;
  const module = parseModuleName(name);
  if (module === undefined) throw unreadable(`"${shown(name)}" is not a module name`);
  if (module.role !== undefined && !read.holdsRoles) throw unreadable(`"${name}" fills a role, which lock format 1 cannot hold`);
  if (!isInstallable(module)) throw unreadable(reserved(name));
  if (entry.kind !== 'object') throw unreadable(`${name} is not an object`);
  for (const [field] of sortedFields(entry.fields)) {
    if (!ENTRY_FIELDS.has(field)) throw refusals.fieldUnknown(`modules.${name}.${shown(field)}`);
  }
  const optionalText = (key: string): string | undefined => {
    const value = entry.fields.get(key);
    if (value === undefined) return undefined;
    if (value.kind !== 'string') throw unreadable(`${name} has a "${key}" that is not text`);
    return value.value;
  };
  const text = (key: string): string => {
    const value = optionalText(key);
    if (value === undefined) throw unreadable(`${name} has no "${key}"`);
    return value;
  };
  const notA = (field: { key: string; value: string }, what: string) => unreadable(`${name} has a "${field.key}" that is not ${what} (${shown(field.value)})`);
  const checked = (field: { key: string; value: string }, rule: { is: (text: string) => boolean; what: string }): string => {
    if (!rule.is(field.value)) throw notA(field, rule.what);
    return field.value;
  };
  const sha256 = { is: isSha256, what: 'a sha256 digest' };
  const version = checked({ key: 'version', value: text('version') }, { is: (value) => versionOf(value) !== undefined, what: 'a version' });
  const readListed = (): boolean => {
    const listedValue = entry.fields.get('listed');
    if (listedValue !== undefined && listedValue.kind !== 'boolean') throw unreadable(`${name} has a "listed" that is not true or false`);
    return listedValue?.value === true;
  };
  const readRange = (): string => {
    const rangeText = text('range');
    const range = rangeOf(rangeText);
    if (range === undefined) throw notA({ key: 'range', value: rangeText }, 'a version range');
    if (!rangeHolds(range, version)) {
      throw unreadable(`${name} has the "range" ${rangeText}, which does not hold its "version" ${version}`);
    }
    return rangeText;
  };
  const nodeValue = entry.fields.get('node');
  if (nodeValue !== undefined) {
    const registry = REGISTRY_FIELDS.find((field) => entry.fields.has(field));
    if (registry !== undefined) {
      throw unreadable(`${name} has both "node" and "${registry}": a Node module is pinned by its npm integrity, never by a registry entry`);
    }
    const pin = readNodePin({ name, value: nodeValue, refusals });
    const listed = readListed();
    const rangeText = readRange();
    // A Node module comes only through the list: nothing else names its package and checksum.
    if (!listed) throw unreadable(`${name} runs as a Node module but is not "listed": a Node module is added only through the modules list`);
    return { name, role: module.role, module, version, range: rangeText, listed, runs: 'node', node: pin };
  }
  const source = checked({ key: 'source', value: text('source') }, { is: isRegistryAddress, what: 'a registry address' });
  const digest = checked({ key: 'digest', value: text('digest') }, sha256);
  const checksumText = optionalText('checksum');
  const checksum = checksumText === undefined ? undefined : checked({ key: 'checksum', value: checksumText }, sha256);
  const listed = readListed();
  const rangeText = readRange();
  const manifestValue = entry.fields.get('manifest');
  if (manifestValue === undefined) throw unreadable(`${name} has no "manifest"`);
  if (manifestValue.kind !== 'object') throw unreadable(`${name} has a "manifest" that is not an object`);
  const manifest = readManifest({ name, version, fields: manifestValue.fields, value: manifestValue, refusals });
  const fields = { name, role: module.role, module, version, source, digest, range: rangeText, listed };
  const kept = checksum === undefined ? {} : { checksum };
  switch (manifest.runs) {
    case 'component':
      if (checksum === undefined) throw unreadable(`${name} runs as a component but has no "checksum"`);
      return { ...fields, runs: 'component', checksum, manifest: manifest.manifest };
    case 'remote':
      return { ...fields, runs: 'remote', ...kept, manifest: manifest.manifest };
    case 'mcp':
      return { ...fields, runs: 'mcp', ...kept, manifest: manifest.manifest };
    default:
      return unreachable(manifest);
  }
}

/** A lock entry's `node` block, each field checked as the list's entry was. */
function readNodePin(read: { name: string; value: JsonValue; refusals: EntryRefusals }): NodePin {
  const { name, value, refusals } = read;
  const { unreadable } = refusals;
  if (value.kind !== 'object') throw unreadable(`${name} has a "node" that is not an object`);
  for (const [field] of sortedFields(value.fields)) {
    if (!NODE_FIELDS.has(field)) throw refusals.fieldUnknown(`modules.${name}.node.${shown(field)}`);
  }
  const text = (key: string): string => {
    const found = value.fields.get(key);
    if (found === undefined) throw unreadable(`${name} has no "node.${key}"`);
    if (found.kind !== 'string') throw unreadable(`${name} has a "node.${key}" that is not text`);
    return found.value;
  };
  const checked = (key: string, what: string, is: (text: string) => boolean): string => {
    const field = text(key);
    if (!is(field)) throw unreadable(`${name} has a "node.${key}" that is not ${what} (${shown(field)})`);
    return field;
  };
  return {
    package: checked('package', 'an npm package name', isPackageName),
    start: checked('start', 'the name of a file in the package', isInstallEntry),
    integrity: checked('integrity', "npm's sha512 integrity", isNpmIntegrity),
    engines: checked('engines', 'a Node version range', isEnginesRange),
  };
}

function isPackageName(text: string): boolean {
  const part = (piece: string) => /^[a-z0-9][a-z0-9._~-]*$/.test(piece);
  if (text.length > 214) return false;
  if (!text.startsWith('@')) return part(text);
  const [scope, name, ...more] = text.slice(1).split('/');
  return more.length === 0 && name !== undefined && part(scope) && part(name);
}

function isInstallEntry(text: string): boolean {
  return /^[A-Za-z0-9][A-Za-z0-9._-]*\.yaml$/.test(text);
}

/** npm's spelling: `sha512-` and the base64 of 64 bytes, so two equal checksums are equal as text. */
function isNpmIntegrity(text: string): boolean {
  if (!text.startsWith('sha512-')) return false;
  const encoded = text.slice('sha512-'.length);
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(encoded)) return false;
  const bytes = Buffer.from(encoded, 'base64');
  return bytes.length === 64 && bytes.toString('base64') === encoded;
}

/** Comparators that each carry an operator, joined by spaces; alternatives by `||`. */
function isEnginesRange(text: string): boolean {
  const comparator = /^(>=|<=|>|<|=|\^|~)\d+(\.\d+){0,2}(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$/;
  return text.split('||').every((alternative) => {
    const comparators = alternative.split(/\s+/).filter((piece) => piece !== '');
    return comparators.length > 0 && comparators.every((piece) => comparator.test(piece));
  });
}

function readManifest(entry: { name: string; version: string; fields: ReadonlyMap<string, JsonValue>; value: JsonValue; refusals: EntryRefusals }): ManifestByKind {
  const { name, version, fields, refusals } = entry;
  const { unreadable } = refusals;
  const notManifest = (why: string) => unreadable(`the manifest for ${name} is not a module manifest: ${why}`);
  for (const [key, value] of sortedFields(fields)) {
    if (!holdsOnlyWholeNumbers(value)) throw notManifest(`the manifest's "${shown(key)}" holds a number that is not a whole number`);
  }
  const text = (key: string): string => {
    const value = fields.get(key);
    if (value === undefined) throw notManifest(`the manifest has no "${key}"`);
    if (value.kind !== 'string') throw notManifest(`the manifest's "${key}" must be a string`);
    return value.value;
  };
  const whole = (key: string): string | undefined => {
    const value = fields.get(key);
    if (value === undefined) return undefined;
    // Step 2 has refused every number that is not whole, so only another type is left here.
    if (value.kind !== 'number') throw notManifest(`the manifest's "${key}" must be a whole number`);
    return value.text;
  };
  const manifestName = text('name');
  const parsedName = parseModuleName(manifestName);
  if (parsedName === undefined || parsedName.role !== undefined) {
    throw notManifest(`the manifest's "name" is "${shown(manifestName)}", which is not a module name (@scope/name, in lower case letters, digits, "-", "_" and ".")`);
  }
  if (!isInstallable(parsedName)) throw notManifest(reserved(manifestName));
  const role = readRole(fields.get('role'), notManifest);
  const written = writtenName({ ...parsedName, role });
  const manifestVersion = text('version');
  const protocol = whole('protocol');
  const protocolMinor = whole('protocolMinor') ?? '0';
  const runsText = text('runs');
  const runs = kindOf(runsText);
  if (runs === undefined) {
    throw notManifest(`the manifest says it runs as "${shown(runsText)}", which @listen-fire/embed does not know (component, remote or mcp)`);
  }
  if (runs !== 'component') text('url');
  const read = { value: entry.value, protocolMinor };
  let locked: ManifestByKind;
  if (runs === 'mcp') {
    locked = { runs, manifest: { ...read, ...(protocol === undefined ? {} : { protocol }), reaches: [], reachesAnyHost: null, addressField: null, capabilities: [] } };
  } else {
    const reaches = readReaches(fields.get('reaches'), notManifest);
    // As listen-fire reads it: only a component's; a remote module is refused by its kind whatever it holds.
    const reachesAnyHost = runs === 'component' ? readReachesAnyHost(fields.get('reachesAnyHost'), notManifest) : null;
    const addressField = runs === 'component' ? readAddressField(fields.get('addressField'), notManifest) : null;
    // As listen-fire reads it: only a component's, after its reaches.
    const capabilities = runs === 'component' ? readCapabilities(fields.get('capabilities'), notManifest) : [];
    if (protocol === undefined) throw notManifest('the manifest has no "protocol", which a component or remote module needs');
    // As listen-fire reads it: a module that fills a role is lent the address its install was given.
    if (role !== undefined && addressField !== null) {
      throw notManifest("the manifest's addressField names an adapter's credential field; a module that fills a role is lent the address given at listen-fire connect --base-url");
    }
    locked = { runs, manifest: { ...read, protocol, reaches, reachesAnyHost, addressField, capabilities } };
  }
  if (written !== name) throw unreadable(`the manifest for ${name} names ${written}`);
  if (manifestVersion !== version) throw unreadable(`the manifest for ${name} says version ${shown(manifestVersion)}, not ${version}`);
  return locked;
}

function readRole(value: JsonValue | undefined, notManifest: (why: string) => InstalledModuleRefused): WireCoreSlotShape | undefined {
  if (value === undefined) return undefined;
  if (value.kind !== 'string') throw notManifest(`the manifest's "role" must be a string`);
  if (!isRole(value.value)) throw notManifest(`the manifest's "role" is "${shown(value.value)}", which is not a role (${CORE_SLOTS.join(', ')})`);
  return value.value;
}

function readReaches(value: JsonValue | undefined, notManifest: (why: string) => InstalledModuleRefused): string[] {
  if (value === undefined) return [];
  if (value.kind !== 'array') throw notManifest(`the manifest's "reaches" must be a list of host names`);
  return value.items.map((item) => {
    if (item.kind !== 'string') throw notManifest(`the manifest's "reaches" must list host names`);
    if (!isHostName(item.value)) {
      throw notManifest(`the manifest's "reaches" lists "${shown(item.value)}", which is not a host name (lower case letters, digits, "-", dots)`);
    }
    return item.value;
  });
}

/** White space as every reader counts it: what JavaScript trims plus the next-line mark, which Rust trims and JavaScript does not (the union is refused). */
const ONLY_WHITE_SPACE = /^[\s\u0085]*$/u;

/** The most characters (Unicode code points, as listen-fire counts them) of a module's `reachesAnyHost`. */
const REACHES_ANY_HOST_MOST_CHARACTERS = 300;

/** As listen-fire's `address_field_name` reads it, in the manifest's words. */
function readAddressField(value: JsonValue | undefined, notManifest: (why: string) => InstalledModuleRefused): string | null {
  if (value === undefined) return null;
  const refused = addressFieldRefusal(value.kind === 'string' ? value.value : '');
  if (refused !== undefined) throw notManifest(`the manifest's ${shown(refused.replace(/^lf\./, ''))}`);
  return value.kind === 'string' ? value.value : null;
}

function readReachesAnyHost(value: JsonValue | undefined, notManifest: (why: string) => InstalledModuleRefused): string | null {
  if (value === undefined) return null;
  if (value.kind !== 'string' || ONLY_WHITE_SPACE.test(value.value) || [...value.value].length > REACHES_ANY_HOST_MOST_CHARACTERS) {
    throw notManifest(`the manifest's reachesAnyHost must be a sentence that says why this module cannot name its hosts`);
  }
  return value.value;
}

/** The capabilities this package knows, as listen-fire's `Capability::LENT`: one lock reads alike in both. The loader refuses any it does not lend, by name. */
const KNOWN_CAPABILITIES: readonly string[] = ['state', 'connect', 'models', 'files'];

function readCapabilities(value: JsonValue | undefined, notManifest: (why: string) => InstalledModuleRefused): string[] {
  if (value === undefined) return [];
  const wrong = () => notManifest(`the manifest's "capabilities" must be a list of names`);
  if (value.kind !== 'array') throw wrong();
  const declared: string[] = [];
  for (const item of value.items) {
    if (item.kind !== 'string') throw wrong();
    if (!KNOWN_CAPABILITIES.includes(item.value)) {
      throw notManifest(`the manifest's capabilities names "${shown(item.value)}", which this @listen-fire/embed does not know (it knows: ${KNOWN_CAPABILITIES.join(', ')})`);
    }
    if (!declared.includes(item.value)) declared.push(item.value);
  }
  return declared;
}

function holdsOnlyWholeNumbers(value: JsonValue): boolean {
  switch (value.kind) {
    case 'null':
    case 'boolean':
    case 'string':
      return true;
    case 'number':
      return isWholeNumber(value.text);
    case 'array':
      return value.items.every(holdsOnlyWholeNumbers);
    case 'object':
      return [...value.fields.values()].every(holdsOnlyWholeNumbers);
    default:
      return unreachable(value);
  }
}
