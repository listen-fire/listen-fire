// The Rust checker (crates/movement-checker), through the movement artifact's
// `check_program` export: the checker a program that runs on the Rust engine
// is held to, at its run and wherever it is validated for one. It reports the
// TypeScript checker's diagnostics, shape and order included (PARITY.md), and
// reads the catalog as the snapshot a run is handed, file imports resolving
// against the snapshot's `files`.
//
// It loads with the engine artifact, which a browser never downloads: the
// editor's live diagnostics stay on the TypeScript checker.

import { callCheckAnswer, callCheckCacheEntry, callCheckCompatible, callCheckProgram, callLanguageStanding, callLanguageVersion, type CheckCallOptions } from '../wasm/loader';
import type { Loc, Span } from '../parser/ast';
import { languageVersionDiagnostic, type LanguageVersion, type LanguageVersionStanding } from '../language_version';
import type { CatalogSnapshot } from '../service/snapshot';
import type { SchemaFieldType, SchemaPositionRef } from '../catalog/types';
import type { Diagnostic } from './diagnostic';
import type { DiagnosticFix, SourceEdit } from './fixes';

export interface RustCheckOptions {
  /** The movement's pin, held to the rule before the artifact is asked: the
   *  artifact checks in its own release's language. */
  languageVersion: LanguageVersion;
  /** Checking for a move up from this release (`CheckOptions.upgradingFrom`). */
  upgradingFrom?: LanguageVersion;
  /** The catalog key of the pure plugin the host limits a listen's senders
   *  with (`@lf-platform/team/isMember`): an upgrade's `MOV_LISTEN_NOW_OPEN`
   *  then carries the check that calls it, as an unsafe fix
   *  (`CheckOptions.limiting_function`). */
  limitingFunction?: string;
  /** The check answer lists each top level function with what it may do
   *  (`CheckAnswer.functions`); the diagnostics alone ignore it. */
  functions?: true;
}

/** A source the Rust checker could not check: it does not parse, or the
 *  snapshot does not load. A source that does not parse is refused at `loc`,
 *  where the parser stopped (1-based); a snapshot is refused at no place in
 *  the source, and has none. */
export class RustCheckRefused extends Error {
  readonly loc?: Loc;

  constructor(message: string, loc?: Loc) {
    super(message);
    this.name = 'RustCheckRefused';
    this.loc = loc;
  }

  /** The refusal an artifact's `{error: {message, loc?}}` reply carries. */
  static of(json: unknown): RustCheckRefused {
    const error = isRecord(json) && isRecord(json.error) ? json.error : undefined;
    const message = typeof error?.message === 'string' ? error.message : 'the Rust checker refused the check';
    return new RustCheckRefused(message, error?.loc !== undefined ? locOf(error.loc) : undefined);
  }
}

/** The language the artifact reads: its release's version. */
export function languageVersion(): LanguageVersion {
  const reply = callLanguageVersion();
  if (!reply.ok || typeof reply.json !== 'string') throw new Error(`language_version: ${JSON.stringify(reply.json)}`);
  return reply.json;
}

/** How `pin` stands against the artifact's release, and the refusal's text
 *  when it does not read it (the rule in Rust: the drift test holds it equal
 *  to `languageVersionStanding`). */
export function languageStanding(pin: string): { standing: LanguageVersionStanding; message: string | null } {
  const reply = callLanguageStanding(pin);
  const json = reply.json;
  if (!reply.ok || !isRecord(json) || !isStanding(json.standing) || (json.message !== null && typeof json.message !== 'string')) {
    throw new Error(`language_standing: ${JSON.stringify(json)}`);
  }
  return { standing: json.standing, message: json.message };
}

function isStanding(value: unknown): value is LanguageVersionStanding {
  return value === 'compatible' || value === 'newer' || value === 'olderKey' || value === 'malformed';
}

/** Every diagnostic the Rust checker reports for `source` against
 *  `snapshot`, warnings and info included. A pin this release does not read
 *  is its standing diagnostic alone, the artifact not asked. */
export function checkSourceInRust(source: string, snapshot: CatalogSnapshot, options: RustCheckOptions): Diagnostic[] {
  const refusal = languageVersionDiagnostic(options.languageVersion);
  if (refusal !== undefined) return [refusal];
  const reply = callCheckProgram(source, JSON.stringify(snapshot), callOptions(options));
  const json: unknown = reply.json;
  if (!reply.ok) throw RustCheckRefused.of(json);
  const diagnostics = isRecord(json) ? json.diagnostics : undefined;
  if (!Array.isArray(diagnostics)) throw new Error('the Rust checker answered no diagnostics');
  return diagnostics.map(diagnosticOf);
}

// ── The check as data ─────────────────────────────────────────────────────────

/** A checker fact about one node, keyed by its AST path (a JSON Pointer from
 *  the Program, `file` naming a library's): a write spread's field list, a
 *  graph spread's copy plan (as plain data), that a graph entry is a
 *  reference, the type a linked write off a record a hop's WHERE chose
 *  creates, the edges awaited off a record that enters the run there, on a
 *  fired function's parameter the edges awaited off each record type its
 *  trigger's arrival carries (by that type; the host's, never the
 *  engine's), that a plain `await` reads its edge's listing first, or the
 *  fields of a node a write field names as an answer's shape (sent as the
 *  field's value), or on an `if` condition the keys each of its type tests
 *  resolved to, or on a node's field or a type argument the type the
 *  written type resolved to (null: the check typed it as nothing), which
 *  the run reads rather than resolving the text again, with the members of
 *  each record that type holds, which the run holds an extracted value to. */
export type Stamp = { file?: string; path: string } & (
  | { spreadFields: readonly string[] }
  | { copy: unknown }
  | { reference: true }
  | { writtenType: string }
  | { opensWaits: readonly string[] }
  | { carriedAwaits: Readonly<Record<string, readonly string[]>> }
  | { listsFirst: true }
  | { nodeSchema: Readonly<Record<string, unknown>> }
  | { isKeys: readonly IsKeysEntry[] }
  | { resolvedType: SchemaFieldType | null; heldRecords?: HeldRecords }
);

/** Each record a resolved type holds, and each those hold in turn, by the
 *  name the holding system's schema knows it by: a type's members, and the
 *  types a union may be. */
export interface HeldRecords {
  positions: Readonly<Record<string, Readonly<Record<string, SchemaFieldType>>>>;
  unions: Readonly<Record<string, readonly string[]>>;
}

/** One `IS` test of an `if` condition: the type as written there (the
 *  engine matches it by its JSON) and the keys the check resolved it to. */
export interface IsKeysEntry {
  type: unknown;
  keys: readonly string[];
}

/** What an import binds: a movement or a node declaration. */
export type LinkedKind = 'movement' | 'shape';

/** One imported name, its declaration an AST path into its file. */
export interface LinkedImportData {
  local: string;
  kind: LinkedKind;
  name: string;
  file: string;
  declaration: string;
}

export interface LinkData {
  imports: LinkedImportData[];
  files: Array<{
    path: string;
    source: string;
    imports: LinkedImportData[];
    exports: Array<{ name: string; kind: LinkedKind; declaration: string }>;
  }>;
}

/** The check as the engine's `check.program` request is answered: every
 *  diagnostic, the import link, the checker's stamps, a plan per
 *  `listen to <traversal>` that checked clean, and each walk a function makes
 *  from a connection (each absent when there is none), as JSON: the engine
 *  reads them (`listenPlansOf`, `functionWalksOf`). */
export interface CheckAnswer {
  diagnostics: AnsweredDiagnostic[];
  link?: LinkData;
  stamps: Stamp[];
  listens?: unknown[];
  walks?: unknown[];
  /** Each place a name is declared, when the check was asked for them
   *  (`bindings` in the check's options). */
  bindings?: DeclaredBinding[];
  /** Each top level function of the program, in source order, with what it
   *  may do, when the check was asked for them (`functions` in the check's
   *  options). A listen's block is not listed, nor is a function of an
   *  imported file. */
  functions?: FunctionFacts[];
}

/** One function of the program (crates/movement-checker/src/functions.rs). */
export interface FunctionFacts {
  name: string;
  parameters: FunctionParameter[];
  /** As declared, else the value type its body hands back; absent when it
   *  hands back nothing, or a record of a system. */
  returns?: string;
  exported: boolean;
  effects: FunctionEffects;
}

export interface FunctionParameter {
  name: string;
  /** As written, without the brackets; absent where none is written. */
  type?: string;
  /** The last parameter may be left out by a caller (`o?: <T>`); absent
   *  when it may not. */
  optional?: true;
}

/** What a function may do, the functions it calls included, as the check
 *  infers it from the body. Whether it may change anything is `writes` and
 *  `links` together. When `complete` is false some call could not be
 *  followed (a plugin that declares no effects, a function of an imported
 *  file), so treat the function as able to do anything. */
export interface FunctionEffects {
  /** It may wait, so a call may give no answer now. */
  suspends: boolean;
  /** The connections it creates, updates or deletes records on. */
  writes: string[];
  /** The connections it links or unlinks records on. */
  links: string[];
  reads: string[];
  ai: boolean;
  now: boolean;
  /** The functions it starts as runs of their own. */
  fires: string[];
  complete: boolean;
}

/** A diagnostic of a check answer. `past`: raised inside code a resumed run
 *  has definitely passed (`resume` in the check's options,
 *  crates/movement-checker/src/resume_view.rs); written only when true. */
export type AnsweredDiagnostic = Diagnostic & { past?: true };

/** A binding's type as a parked run saves it
 *  (crates/movement-checker/src/written_type.rs): a plain value's type as a
 *  catalog writes a field's (`null`: untyped), or `live` for a value made
 *  only of records of a system and files, a system, or a closure, typed by
 *  the program when the run resumes. */
export type WrittenBindingType = { field: WrittenFieldType | null } | { live: true };

/** A field type as the checker writes one (`Ty::to_schema`): every
 *  `SchemaFieldType`, and what only the checker's typing builds, which a
 *  schema never declares: a union, a tuple's rest, a dict's known keys, and
 *  a record nobody can name. */
export type WrittenFieldType =
  | Exclude<SchemaFieldType, { kind: 'list' | 'tuple' | 'dict' | 'maybeAbsent' | 'branded' | 'record' }>
  | { kind: 'list'; of: WrittenFieldType; unordered?: true }
  | {
      kind: 'tuple';
      of: Array<WrittenFieldType | null>;
      /** From slot `at` on, every slot is `of` (`null`: untyped). */
      rest?: { at: number; of: WrittenFieldType | null };
    }
  /** `shape`: a literal's keys, in their order, each typed (`null`: untyped). */
  | { kind: 'dict'; of: WrittenFieldType; shape?: Record<string, WrittenFieldType | null> }
  | { kind: 'maybeAbsent'; of: WrittenFieldType }
  | { kind: 'branded'; of: WrittenFieldType; brands: string[] }
  | { kind: 'union'; of: WrittenFieldType[] }
  | { kind: 'record'; position?: SchemaPositionRef };

/** Where a name is declared (`file` absent: the program checked; `at` the
 *  line and column its declaration starts at), and its written type: absent
 *  where the type has no faithful written form. */
export interface DeclaredBinding {
  file?: string;
  at: readonly [line: number, col: number];
  name: string;
  type?: WrittenBindingType;
}

/** `checkSourceInRust` as data (crates/movement-checker/src/answer.rs). */
export function checkAnswerInRust(source: string, snapshot: CatalogSnapshot, options: RustCheckOptions): CheckAnswer {
  const refusal = languageVersionDiagnostic(options.languageVersion);
  if (refusal !== undefined) return { diagnostics: [refusal], stamps: [] };
  const reply = callCheckAnswer(source, JSON.stringify(snapshot), callOptions(options));
  const json: unknown = reply.json;
  if (!reply.ok) throw RustCheckRefused.of(json);
  return checkAnswerOf(json);
}

/** A check's answer as the checker writes it (`checkAnswerInRust`'s reply,
 *  or a check cache entry's `answer`), read. */
export function checkAnswerOf(json: unknown): CheckAnswer {
  if (!isRecord(json) || !Array.isArray(json.diagnostics) || !Array.isArray(json.stamps)) {
    throw new Error(`the Rust checker answered no check: ${JSON.stringify(json)?.slice(0, 200)}`);
  }
  return {
    diagnostics: json.diagnostics.map(diagnosticOf),
    stamps: json.stamps.map(stampOf),
    ...(json.link !== undefined ? { link: linkOf(json.link) } : {}),
    ...(Array.isArray(json.listens) ? { listens: json.listens } : {}),
    ...(Array.isArray(json.walks) ? { walks: json.walks } : {}),
    ...(json.functions !== undefined ? { functions: functionListOf(json.functions) } : {}),
  };
}

/** One entry of a host's check cache (docs/contracts/host-families.md, "The
 *  check cache"), as the engine handed it: the host keeps it whole and hands
 *  it back to a later run of the same text. Of its content a host reads only
 *  `systems`, to know which connected systems a run of the text uses. */
export interface CheckCacheEntry {
  key: string;
  zones: string[];
  /** Each connected system's description the check looked up; only these
   *  are part of the key. Absent: the check read every one. */
  systems?: CheckedSystem[];
  answer: Record<string, unknown>;
}

/** One description a check looked up: the module, the connection it is
 *  reached by (empty for none), and the schema looked for. */
export interface CheckedSystem {
  adapter: string;
  connection: string;
  schema: string;
}

function isCheckedSystem(value: unknown): value is CheckedSystem {
  return isRecord(value) && typeof value.adapter === 'string' && typeof value.connection === 'string' && typeof value.schema === 'string';
}

/** Whether `value` has the shape of a check cache entry (a host reads one
 *  back from a store or from an engine's answer). */
export function isCheckCacheEntry(value: unknown): value is CheckCacheEntry {
  return (
    isRecord(value) &&
    typeof value.key === 'string' &&
    Array.isArray(value.zones) &&
    value.zones.every((zone) => typeof zone === 'string') &&
    (value.systems === undefined || (Array.isArray(value.systems) && value.systems.every(isCheckedSystem))) &&
    isRecord(value.answer)
  );
}

/** The entry a run of `source` on `snapshot` would hand back for its host's
 *  check cache, made by the check that run makes, without running anything:
 *  undefined when that check refuses the text (the host's own check says
 *  why). With `kept`, an earlier entry of the same text: `kept` itself
 *  when the engine's key, computed from this request, matches it, with no
 *  check made, as a run handed it would. */
export function checkCacheEntryInRust(
  source: string,
  snapshot: CatalogSnapshot,
  options: { languageVersion: string; snapshotModels?: readonly string[] | null; kept?: CheckCacheEntry },
): CheckCacheEntry | undefined {
  const request = {
    source,
    languageVersion: options.languageVersion,
    catalog: snapshot,
    ...(options.snapshotModels !== undefined ? { snapshotModels: options.snapshotModels } : {}),
    ...(options.kept !== undefined ? { kept: options.kept } : {}),
  };
  const reply = callCheckCacheEntry(JSON.stringify(request));
  const json: unknown = reply.json;
  if (!reply.ok) throw RustCheckRefused.of(json);
  if (isRecord(json) && json.refused === true) return undefined;
  if (isRecord(json) && json.matches === true && options.kept !== undefined) return options.kept;
  if (isRecord(json) && isCheckCacheEntry(json.freshCheck)) return json.freshCheck;
  throw new Error(`the engine answered no check cache entry: ${JSON.stringify(json)?.slice(0, 200)}`);
}

function functionListOf(value: unknown): FunctionFacts[] {
  if (!Array.isArray(value)) throw notAFunctionList(value);
  return value.map(functionFactsOf);
}

function notAFunctionList(value: unknown): Error {
  return new Error(`the Rust checker answered a function list that does not read: ${JSON.stringify(value)?.slice(0, 200)}`);
}

function isStrings(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === 'string');
}

/** One entry of the check answer's function list, validated. */
export function functionFactsOf(value: unknown): FunctionFacts {
  if (
    !isRecord(value) ||
    typeof value.name !== 'string' ||
    !Array.isArray(value.parameters) ||
    (value.returns !== undefined && typeof value.returns !== 'string') ||
    typeof value.exported !== 'boolean'
  ) {
    throw notAFunctionList(value);
  }
  const parameters = value.parameters.map((parameter: unknown): FunctionParameter => {
    if (
      !isRecord(parameter) ||
      typeof parameter.name !== 'string' ||
      (parameter.type !== undefined && typeof parameter.type !== 'string') ||
      (parameter.optional !== undefined && parameter.optional !== true)
    ) {
      throw notAFunctionList(value);
    }
    return {
      name: parameter.name,
      ...(typeof parameter.type === 'string' ? { type: parameter.type } : {}),
      ...(parameter.optional === true ? { optional: true as const } : {}),
    };
  });
  const effects = value.effects;
  if (
    !isRecord(effects) ||
    typeof effects.suspends !== 'boolean' ||
    !isStrings(effects.writes) ||
    !isStrings(effects.links) ||
    !isStrings(effects.reads) ||
    typeof effects.ai !== 'boolean' ||
    typeof effects.now !== 'boolean' ||
    !isStrings(effects.fires) ||
    typeof effects.complete !== 'boolean'
  ) {
    throw notAFunctionList(value);
  }
  return {
    name: value.name,
    parameters,
    ...(typeof value.returns === 'string' ? { returns: value.returns } : {}),
    exported: value.exported,
    effects: {
      suspends: effects.suspends,
      writes: effects.writes,
      links: effects.links,
      reads: effects.reads,
      ai: effects.ai,
      now: effects.now,
      fires: effects.fires,
      complete: effects.complete,
    },
  };
}

/** The engine's `check.compatible` request (an `IS <Decl>` test of a
 *  system's record), answered by the Rust checker's comparator
 *  (crates/movement-checker/src/compatible.rs): `{fits}`, or `{undescribed}`
 *  when the schema enumerates nothing at the record type. */
export function compatibleInRust(request: {
  source: string;
  declaration: string;
  schema: unknown;
  recordType: string;
  path?: readonly string[];
}): { fits: boolean } | { undescribed: true } {
  const reply = callCheckCompatible(JSON.stringify(request));
  const json: unknown = reply.json;
  if (!reply.ok) throw RustCheckRefused.of(json);
  if (isRecord(json) && json.undescribed === true) return { undescribed: true };
  if (isRecord(json) && typeof json.fits === 'boolean') return { fits: json.fits };
  throw new Error(`the Rust checker answered check.compatible with ${JSON.stringify(json)}`);
}

function callOptions(options: RustCheckOptions): CheckCallOptions {
  return {
    ...(options.upgradingFrom !== undefined ? { upgradingFrom: options.upgradingFrom } : {}),
    ...(options.limitingFunction !== undefined ? { limitingFunction: options.limitingFunction } : {}),
    ...(options.functions === true ? { functions: true } : {}),
  };
}

/** Every fact a stamp may carry; a stamp carries exactly one, as the
 *  engine's `join_check` holds it to. */
export const STAMP_FACTS = ['spreadFields', 'copy', 'reference', 'writtenType', 'opensWaits', 'carriedAwaits', 'listsFirst', 'nodeSchema', 'isKeys', 'resolvedType'] as const;

/** One stamp as the Rust checker answers it: a path, and exactly one fact. */
export function stampOf(value: unknown): Stamp {
  if (!isRecord(value) || typeof value.path !== 'string' || (value.file !== undefined && typeof value.file !== 'string')) {
    throw new Error(`the Rust checker answered a stamp that is not one: ${JSON.stringify(value)}`);
  }
  const facts = STAMP_FACTS.filter((fact) => value[fact] !== undefined);
  if (facts.length > 1) {
    throw new Error(`the Rust checker answered a stamp of more than one fact (${facts.join(', ')}): ${JSON.stringify(value)}`);
  }
  const at = { path: value.path, ...(typeof value.file === 'string' ? { file: value.file } : {}) };
  if (Array.isArray(value.spreadFields) && value.spreadFields.every((f) => typeof f === 'string')) {
    return { ...at, spreadFields: value.spreadFields };
  }
  if (value.copy !== undefined) return { ...at, copy: value.copy };
  if (value.reference === true) return { ...at, reference: true };
  if (typeof value.writtenType === 'string') return { ...at, writtenType: value.writtenType };
  if (Array.isArray(value.opensWaits) && value.opensWaits.every((e) => typeof e === 'string')) {
    return { ...at, opensWaits: value.opensWaits };
  }
  const carriedAwaits = edgesByTypeOf(value.carriedAwaits);
  if (carriedAwaits !== undefined) return { ...at, carriedAwaits };
  if (value.listsFirst === true) return { ...at, listsFirst: true };
  if (isRecord(value.nodeSchema)) return { ...at, nodeSchema: value.nodeSchema };
  const isKeys = isKeysOf(value.isKeys);
  if (isKeys !== undefined) return { ...at, isKeys };
  const resolvedType = value.resolvedType;
  if (resolvedType === null || isFieldType(resolvedType)) {
    if (value.heldRecords === undefined) return { ...at, resolvedType };
    if (!isHeldRecords(value.heldRecords)) {
      throw new Error(`the Rust checker answered a stamp whose held records are not a map: ${JSON.stringify(value)}`);
    }
    return { ...at, resolvedType, heldRecords: value.heldRecords };
  }
  throw new Error(`the Rust checker answered a stamp that stamps nothing: ${JSON.stringify(value)}`);
}

/** A field type as a catalog writes it: a scalar's name, or a composite
 *  (`{ kind, … }`), carried to the engine as the checker wrote it. */
function isFieldType(value: unknown): value is SchemaFieldType {
  return typeof value === 'string' || (isRecord(value) && typeof value.kind === 'string');
}

function isHeldRecords(value: unknown): value is HeldRecords {
  if (!isRecord(value) || !isRecord(value.positions) || !isRecord(value.unions)) return false;
  const members = Object.values(value.positions).every((type) => isRecord(type) && Object.values(type).every(isFieldType));
  const unions = Object.values(value.unions).every((of) => Array.isArray(of) && of.every((name) => typeof name === 'string'));
  return members && unions;
}

/** The tests of one condition, or undefined when `value` is not that. */
function isKeysOf(value: unknown): IsKeysEntry[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const tests: IsKeysEntry[] = [];
  for (const entry of value) {
    if (!isRecord(entry) || entry.type === undefined || !isStrings(entry.keys)) return undefined;
    tests.push({ type: entry.type, keys: entry.keys });
  }
  return tests;
}

/** Edges by record type, or undefined when `value` is not that. */
function edgesByTypeOf(value: unknown): Record<string, string[]> | undefined {
  if (!isRecord(value)) return undefined;
  const byType: Record<string, string[]> = {};
  for (const [recordType, edges] of Object.entries(value)) {
    if (!Array.isArray(edges) || !edges.every((edge): edge is string => typeof edge === 'string')) return undefined;
    byType[recordType] = edges;
  }
  return byType;
}

function linkOf(value: unknown): LinkData {
  if (!isRecord(value) || !Array.isArray(value.imports) || !Array.isArray(value.files)) {
    throw new Error(`the Rust checker answered a link that is not one: ${JSON.stringify(value)?.slice(0, 200)}`);
  }
  return {
    imports: value.imports.map(linkedImportOf),
    files: value.files.map((file: unknown) => {
      if (!isRecord(file) || typeof file.path !== 'string' || typeof file.source !== 'string' || !Array.isArray(file.imports) || !Array.isArray(file.exports)) {
        throw new Error(`the Rust checker answered a linked file that is not one: ${JSON.stringify(file)?.slice(0, 200)}`);
      }
      return {
        path: file.path,
        source: file.source,
        imports: file.imports.map(linkedImportOf),
        exports: file.exports.map((exported: unknown) => {
          if (!isRecord(exported) || typeof exported.name !== 'string' || typeof exported.declaration !== 'string') {
            throw new Error(`the Rust checker answered an export that is not one: ${JSON.stringify(exported)}`);
          }
          return { name: exported.name, kind: linkedKindOf(exported.kind), declaration: exported.declaration };
        }),
      };
    }),
  };
}

function linkedImportOf(value: unknown): LinkedImportData {
  if (
    !isRecord(value) ||
    typeof value.local !== 'string' ||
    typeof value.name !== 'string' ||
    typeof value.file !== 'string' ||
    typeof value.declaration !== 'string'
  ) {
    throw new Error(`the Rust checker answered an import that is not one: ${JSON.stringify(value)}`);
  }
  return { local: value.local, kind: linkedKindOf(value.kind), name: value.name, file: value.file, declaration: value.declaration };
}

function linkedKindOf(value: unknown): LinkedKind {
  if (value === 'movement' || value === 'shape') return value;
  throw new Error(`the Rust checker answered the import kind ${JSON.stringify(value)}`);
}

/** One diagnostic of an artifact's reply, validated.
 *
 * @internal Used by the story analysis's wrapper (checker/story_analysis.ts). */
export function diagnosticOf(value: unknown): AnsweredDiagnostic {
  if (!isRecord(value) || typeof value.code !== 'string' || typeof value.message !== 'string') {
    throw new Error(`the Rust checker answered a diagnostic that is not one: ${JSON.stringify(value)}`);
  }
  const severity = value.severity;
  if (severity !== undefined && severity !== 'warning' && severity !== 'info') {
    throw new Error(`the Rust checker answered the severity ${JSON.stringify(severity)}`);
  }
  return {
    code: value.code,
    message: value.message,
    span: spanOf(value.span),
    ...(severity !== undefined ? { severity } : {}),
    ...(value.upgrade === true ? { upgrade: true } : {}),
    ...(value.fix !== undefined ? { fix: fixOf(value.fix) } : {}),
    ...(typeof value.file === 'string' ? { file: value.file } : {}),
    ...(value.past === true ? { past: true as const } : {}),
  };
}

function fixOf(value: unknown): DiagnosticFix {
  const edits = isRecord(value) ? value.edits : undefined;
  if (!Array.isArray(edits)) throw new Error(`the Rust checker answered a fix with no edits: ${JSON.stringify(value)}`);
  return {
    edits: edits.map((edit): SourceEdit => {
      if (!isRecord(edit) || typeof edit.text !== 'string') throw new Error(`the Rust checker answered an edit that is not one: ${JSON.stringify(edit)}`);
      return { span: spanOf(edit.span), text: edit.text };
    }),
    ...(isRecord(value) && value.safe === true ? { safe: true as const } : {}),
  };
}

function spanOf(value: unknown): Span {
  if (!isRecord(value)) throw new Error(`the Rust checker answered a span that is not one: ${JSON.stringify(value)}`);
  return { start: locOf(value.start), end: locOf(value.end) };
}

function locOf(value: unknown): Loc {
  if (!isRecord(value) || typeof value.line !== 'number' || typeof value.col !== 'number') {
    throw new Error(`the Rust checker answered a position that is not one: ${JSON.stringify(value)}`);
  }
  return { line: value.line, col: value.col };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}
