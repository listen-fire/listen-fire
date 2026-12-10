// The language surface (plans/naming-rethink-2026-10-14/5_design.md):
// its spelling table and rewrite live in Rust (crates/movement-parser/src/surface);
// this is the TypeScript's view of them through the WASM.

import type { Span } from './ast';
import type { DiagnosticFix } from '../checker/fixes';
import { callParser } from '../wasm/loader';

/** An old spelling in a current program: refused, its rewrite as the fix.
 *  `Program.spelling` carries them; both checkers report each as a diagnostic. */
export interface SpellingFinding {
  code: string;
  message: string;
  span: Span;
  fix?: DiagnosticFix;
  /** The bare name a call is written with, when the finding is about that
   *  name (`upper(x)`): it stands only where the program does not bind the
   *  name itself, which the checker, holding the scopes, decides. The span
   *  starts where the call does. */
  unlessBound?: string;
  /** The fix keeps the meaning only where the program binds none of these
   *  names at the finding (an old `SORT` key read an outer variable of its
   *  name first): the checker, holding the scopes, unmarks it there. The span
   *  starts where the call does. */
  unsafeIfBound?: string[];
  /** A call with named arguments (they are positional): its
   *  arguments as written, for the checker to order by the callee's
   *  parameters. The finding stands only where the checker can. */
  named?: NamedCall;
}

export interface NamedCall {
  callee: string;
  args: Array<{ name: string; text: string; at: { line: number; col: number } }>;
}

/** `message` naming every built-in it quotes as the language spells it
 *  (`Text.upper`). */
export function spellMessage(message: string): string {
  const { ok, json } = callParser('spell_message', message, []);
  if (!ok || typeof json !== 'string') throw new Error(`spell_message: ${JSON.stringify(json)}`);
  return json;
}

/** A plugin's name: its registry name or catalog key in
 *  camelCase (`fetch_url` → `fetchUrl`), one spelling, matched exactly. */
export function pluginName(key: string): string {
  const { ok, json } = callParser('plugin_name', key, []);
  if (!ok || typeof json !== 'string') throw new Error(`plugin_name: ${JSON.stringify(json)}`);
  return json;
}

/** Program text a diagnostic suggests (`EXISTS(x)`, `AT(r, 0)`, `IF … THEN
 *  "Yes" ELSE "No" END`), written in the canonical spelling and rewritten by
 *  the parser's own spelling fixes (`x != null`, `r[0]`, `… ? "Yes" : "No"`).
 *  `…` stands for any expression. Pass only code: a text that parses is
 *  rewritten. */
export function spellCode(code: string): string {
  const { ok, json } = callParser('spell_code', code, []);
  if (!ok || typeof json !== 'string') throw new Error(`spell_code: ${JSON.stringify(json)}`);
  return json;
}

/** A word of code in prose (`negated by NOT`, `narrow with an IS test`),
 *  quoted as a symbol or lower case (`negated by '!'`). */
export function spellWord(word: string): string {
  return `'${spellCode(word)}'`;
}

/** The head of an `if` a diagnostic suggests (`if EXISTS(x)`): its condition
 *  parenthesised and respelled (`if (x != null)`). For a suggestion whose
 *  body is not code. */
export function spellIf(condition: string): string {
  return `if (${spellCode(condition)})`;
}

export interface SpellingRow {
  canonical: string;
  current: string;
  shape: string;
  oldOnly: boolean;
  newOnly: boolean;
  /** Refused by name in this release (`List.sum`): still read into the tree
   *  it always named, never taught or offered. */
  retired: boolean;
  /** Retired with no successor (`ai`, removed in 0.17): the checker refuses
   *  the tree it reads into. */
  removed: boolean;
}

export interface SurfaceTable {
  spellings: SpellingRow[];
  namespaces: string[];
  coreWords: string[];
  walkCaps: [string, string][];
  operators: [string, string][];
  statementWords: [string, string][];
}

let table: SurfaceTable | undefined;

/** The spelling table, read once from the WASM. */
export function surfaceTable(): SurfaceTable {
  if (table === undefined) {
    const { ok, json } = callParser('surface_table', '', []);
    if (!ok || !isTable(json)) throw new Error(`surface_table: ${JSON.stringify(json)}`);
    table = json;
  }
  return table;
}

function isTable(value: unknown): value is SurfaceTable {
  return (
    isRecord(value) &&
    Array.isArray(value.spellings) &&
    value.spellings.every(isSpellingRow) &&
    isTextList(value.namespaces) &&
    isTextList(value.coreWords) &&
    isPairList(value.walkCaps) &&
    isPairList(value.operators) &&
    isPairList(value.statementWords)
  );
}

function isSpellingRow(value: unknown): value is SpellingRow {
  return (
    isRecord(value) &&
    typeof value.canonical === 'string' &&
    typeof value.current === 'string' &&
    typeof value.shape === 'string' &&
    typeof value.oldOnly === 'boolean' &&
    typeof value.newOnly === 'boolean' &&
    typeof value.retired === 'boolean' &&
    typeof value.removed === 'boolean'
  );
}

function isTextList(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((v) => typeof v === 'string');
}

function isPairList(value: unknown): value is [string, string][] {
  return Array.isArray(value) && value.every((v) => isTextList(v) && v.length === 2);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** What a name a program binds hides exactly as written: a
 *  core word or a standard namespace (Rust: `table::hidden_by`). */
export function hiddenBy(name: string): string | undefined {
  const { coreWords, namespaces } = surfaceTable();
  if (coreWords.includes(name)) return `the core word \`${name}\``;
  if (namespaces.includes(name)) return `the namespace \`${name}\``;
  return undefined;
}

/** Whether the spelling table respells the built-in the tree names
 *  `canonical` (in any letter case, as the older language reads it). */
export function isRespelled(canonical: string): boolean {
  const folded = canonical.toUpperCase();
  return surfaceTable().spellings.some((s) => !s.newOnly && s.canonical.toUpperCase() === folded);
}
