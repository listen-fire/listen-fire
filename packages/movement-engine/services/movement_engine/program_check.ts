// The check every run on this engine passes before it executes: the
// language-version pin, the parse and the Rust checker (crates/movement-
// checker, in the movement artifact), throwing MOVENG_LANGUAGE_VERSION,
// MOVENG_PARSE or MOVENG_CHECK. A run is checked before its segment opens
// (`checkPinnedInRust`), then by the engine itself as the segment starts (its
// native check). The `check.program` host call (rust_host.ts), which only a
// segment started without the native check makes, is answered by the same
// checker as data (`checkAnswerInRust`): its diagnostics, the import link and
// the checker's stamps. A clean or warning-only check answers; a check with an
// error throws MOVENG_CHECK, its error diagnostics (each with its span) in the
// error's `details`.
//
// The stamps are what the checker settles on nodes that the engine reads: on
// a write's spread the fields it stands for, on a graph's spread what it
// copies, on a graph entry whose value is a record that the entry is an edge
// holding it. Each is keyed by its node's place in the program's JSON — the
// AST path scheme:
//
//   path = a JSON Pointer (RFC 6901) from the Program object to the stamped
//          node, through the keys and array indices of the Program exactly
//          as the parser emits it: `/statements/2/body/0/write/spreads/1`.
//   file = absent for the program run; a library file's path for a stamp in
//          a file it imports (the same pointer, from that file's Program).
//
// A call nested in an expression (`FIRST(MAP(xs, (x) => …))`) continues the
// pointer through the slot it is written in: `<slot>/nested/<start>-<end>/value`
// is the right-hand side the call reads as, `start` and `end` its extent in
// the slot's text (UTF-16 offsets).

import { createHash } from 'node:crypto';

import { functionWalkSchema } from 'engine-contracts';
import {
  LANGUAGE_VERSION,
  languageVersion as artifactLanguageVersion,
  languageVersionDiagnostic,
  checkAnswerInRust as rustCheckAnswer,
  checkAnswerOf,
  checkCacheEntryInRust,
  checkSourceInRust,
} from 'movement-lang';
import { rustParseProgram } from 'movement-lang/parser/rust_parser';

import type { FunctionWalk } from 'engine-contracts';
import type { CatalogSnapshot, CheckAnswer, CheckCacheEntry, Diagnostic, LanguageVersion, Program } from 'movement-lang';

import { runChatModels } from './ai_tiers';
import { MovementEngineError } from './errors';

/**
 * Diagnostics an author may no longer WRITE, but a saved program may still
 * RUN. A retirement refuses the construct where a program is authored; it must
 * not stop automations that were saved while the construct was legal, so the
 * run gate lets exactly these through and the engine still executes them.
 */
const RETIRED_BUT_STILL_RUNNABLE = new Set<string>(['MOV_WRITE_SHAPE_RETIRED']);

export interface CheckInput {
  source: string;
  catalog: CatalogSnapshot;
  languageVersion?: LanguageVersion;
  /** Checking for a move up from this version (`upgradingFrom`). */
  upgradingFrom?: LanguageVersion;
  /** `checkAnswerInRust` lists each top level function with what it may do
   *  (`CheckAnswer.functions`); the diagnostics alone ignore it. */
  functions?: true;
}

/** The pin, the parse: MOVENG_LANGUAGE_VERSION, or MOVENG_PARSE with where
 *  the parser stopped as its details (`{ loc }`, 1-based). */
export function parsePinned(input: Pick<CheckInput, 'source' | 'languageVersion'>): Program {
  const languageVersion = input.languageVersion ?? LANGUAGE_VERSION;
  // The pin is answered before the source is read: a version this release
  // cannot honour must fail as exactly that, not as whatever the current
  // grammar makes of the text.
  const versionDiagnostic = languageVersionDiagnostic(languageVersion);
  if (versionDiagnostic !== undefined) {
    throw new MovementEngineError('MOVENG_LANGUAGE_VERSION', versionDiagnostic.message, [
      versionDiagnostic,
    ]);
  }
  const parsed = rustParseProgram(input.source, languageVersion);
  if (!parsed.ok) {
    const { message, loc } = parsed.refusal;
    throw new MovementEngineError('MOVENG_PARSE', `${message} (line ${loc.line}, col ${loc.col})`, { loc });
  }
  return parsed.value;
}

/** The pin, the parse and the Rust checker, the check a run on the Rust
 *  engine is held to, before anything of the run reaches its host. Error
 *  severity only blocks: info diagnostics (MOV_LISTEN_MISSING — a
 *  dispatchable movement with no listen) never do. The engine checks again
 *  as its segment starts (its native check), and it is that check whose
 *  stamps and link the run reads; this one answers only whether the run may
 *  open a segment at all. */
export function checkPinnedInRust(input: CheckInput): Diagnostic[] {
  const languageVersion = input.languageVersion ?? LANGUAGE_VERSION;
  parsePinned(input);
  const diagnostics = checkSourceInRust(input.source, input.catalog, {
    languageVersion,
    ...(input.upgradingFrom !== undefined ? { upgradingFrom: input.upgradingFrom } : {}),
  });
  throwIfBlocking(diagnostics);
  return diagnostics;
}

/**
 * The checks a host keeps between runs, as a cache (docs/contracts/
 * host-families.md, "The check cache"): for each program whose check passed,
 * the engine's own answer of that check, filed under everything the check
 * reads (the artifact's own release, the source, the pin, `upgradingFrom` and
 * the catalog's content as the checker is handed it). A run of the same
 * program on the same catalog is not checked before its segment, and its
 * segment is handed the answer: the engine checks only when the answer's
 * key, which it computes itself, does not match, and then hands back a fresh
 * answer, which replaces the kept one. A segment on a catalog whose connected
 * systems' descriptions changed since is handed the last answer kept for its
 * text: the engine's key covers only the descriptions that check read, so a
 * system the text does not use costs no check. Only a pass is kept: a program that
 * fails is checked, and refused, every time. Up to `limit` passes are kept;
 * the oldest goes first. A cache lost costs a check, never a different run.
 */
export class KeptChecks {
  readonly #kept = new Map<string, CheckCacheEntry | null>();
  // The last entry kept for each text, by everything but the connected systems' descriptions.
  readonly #byText = new Map<string, CheckCacheEntry>();
  readonly #limit: number;

  constructor(options: { limit: number }) {
    if (!Number.isSafeInteger(options.limit) || options.limit < 1) {
      throw new Error(`a kept check limit is a whole number of at least 1, not ${String(options.limit)}`);
    }
    this.#limit = options.limit;
  }

  /** The check of `input` before its segment, unless the same check passed
   *  before: made by the engine, whose answer is kept for the segment. A
   *  pass kept for the same text on a catalog that differs only in its
   *  connected systems' descriptions answers when the engine's own key
   *  matches it (a system the text does not use, described again, costs no
   *  check). A text it refuses is checked by `checkPinnedInRust`, which
   *  throws why. True when a kept pass answered. */
  check(input: CheckInput): boolean {
    const key = checkKeyOf(input);
    if (this.#kept.has(key)) return true;
    const kept = this.#byText.get(textKeyOf(input));
    const entry = checkCacheEntryOf(input, kept);
    if (entry === undefined) {
      checkPinnedInRust(input);
      this.#set(key, null);
      return false;
    }
    this.#set(key, entry, textKeyOf(input));
    return entry === kept;
  }

  /** The answer of `input`'s check: the kept one, else made now by the
   *  engine and kept. Undefined for a text the engine's check refuses, of
   *  which nothing is kept. Throws for a pin or a parse it refuses, as
   *  `parsePinned`. */
  answerOf(input: CheckInput): CheckAnswer | undefined {
    const key = checkKeyOf(input);
    const kept = this.#kept.get(key) ?? checkCacheEntryOf(input);
    if (kept === undefined) return undefined;
    this.#set(key, kept, textKeyOf(input));
    return checkAnswerOf(kept.answer);
  }

  /** What a segment of `input` is handed of this cache, and how it hands a
   *  fresh answer back. With none kept for `input`'s exact catalog, the
   *  last kept for the same text on a catalog that differs at most in its
   *  connected systems' descriptions: its key covers only those the check
   *  read, so a system the text does not use, described again, costs no
   *  check. The engine decides by the key. */
  slotFor(input: CheckInput): CheckCacheSlot {
    const key = checkKeyOf(input);
    const kept = this.#kept.get(key) ?? this.#byText.get(textKeyOf(input));
    return { ...(kept !== undefined ? { kept } : {}), keep: (fresh) => this.#set(key, fresh, textKeyOf(input)) };
  }

  /** The kept answer of `input`'s check, if one is kept. */
  entryOf(input: CheckInput): CheckCacheEntry | undefined {
    return this.#kept.get(checkKeyOf(input)) ?? undefined;
  }

  /** `input` checked afresh by the engine, whatever is kept, as a check in
   *  the background makes it: a pass replaces the kept answer; a refusal
   *  keeps nothing, so the next run of the text checks and is refused as a
   *  fresh check refuses it. Every diagnostic of the check. Throws for a
   *  pin or a parse it refuses, as `parsePinned`. */
  checkAgain(input: CheckInput): { checks: boolean; diagnostics: Diagnostic[] } {
    const entry = checkCacheEntryOf(input);
    if (entry === undefined) {
      this.#kept.delete(checkKeyOf(input));
      return { checks: false, diagnostics: checkSourceInRust(input.source, input.catalog, { languageVersion: input.languageVersion ?? LANGUAGE_VERSION }) };
    }
    this.keep(input, entry);
    return { checks: true, diagnostics: checkAnswerOf(entry.answer).diagnostics };
  }

  /** Keep `entry` as the answer of `input`'s check (one read back from a
   *  store, or a check made again in the background). */
  keep(input: CheckInput, entry: CheckCacheEntry): void {
    this.#set(checkKeyOf(input), entry, textKeyOf(input));
  }

  #set(key: string, entry: CheckCacheEntry | null, textKey?: string): void {
    this.#kept.delete(key);
    if (this.#kept.size >= this.#limit) this.#kept.delete(this.#kept.keys().next().value ?? '');
    this.#kept.set(key, entry);
    if (entry === null || textKey === undefined) return;
    this.#byText.delete(textKey);
    if (this.#byText.size >= this.#limit) this.#byText.delete(this.#byText.keys().next().value ?? '');
    this.#byText.set(textKey, entry);
  }
}

/** What one segment is handed of its host's check cache. */
export interface CheckCacheSlot {
  kept?: CheckCacheEntry;
  keep(fresh: CheckCacheEntry): void;
}

/**
 * The engine's answer of `input`'s check as a segment of it would make it,
 * for the cache, with nothing run: its catalog, models and pin written as
 * the segment's input writes them (rust_engine.ts `segmentInput`), so the
 * segment computes the same key. Undefined for a text the check refuses;
 * throws for a pin or a parse it refuses, as `parsePinned`. `kept` itself,
 * with no check made, when the engine's key matches it, as a segment handed
 * it would decide.
 */
export function checkCacheEntryOf(input: CheckInput, kept?: CheckCacheEntry): CheckCacheEntry | undefined {
  parsePinned(input);
  return checkCacheEntryInRust(
    input.source,
    { ...input.catalog, models: runChatModels(input.catalog) },
    { languageVersion: input.languageVersion ?? LANGUAGE_VERSION, snapshotModels: input.catalog.models ?? null, ...(kept !== undefined ? { kept } : {}) },
  );
}

/** Everything `checkPinnedInRust` reads, as one key. */
function checkKeyOf(input: CheckInput): string {
  return createHash('sha256')
    .update(JSON.stringify([artifactLanguageVersion(), input.source, input.languageVersion ?? LANGUAGE_VERSION, input.upgradingFrom ?? null]))
    .update(JSON.stringify(input.catalog))
    .digest('hex');
}

/** `checkKeyOf` without the connected systems' descriptions. */
function textKeyOf(input: CheckInput): string {
  const adapters = Object.fromEntries(Object.entries(input.catalog.adapters).map(([name, { schemas: _schemas, ...adapter }]) => [name, adapter]));
  return createHash('sha256')
    .update(JSON.stringify([artifactLanguageVersion(), input.source, input.languageVersion ?? LANGUAGE_VERSION, input.upgradingFrom ?? null]))
    .update(JSON.stringify({ ...input.catalog, adapters }))
    .digest('hex');
}

/** `checkPinnedInRust`, answered as data (the `check.program` host call): the
 *  import link, the checker's stamps and the diagnostics of a clean or
 *  warning-only check. A check with an error throws MOVENG_CHECK, its error
 *  diagnostics (each with its span) in `details`. */
export function checkAnswerInRust(input: CheckInput): CheckAnswer {
  const languageVersion = input.languageVersion ?? LANGUAGE_VERSION;
  parsePinned(input);
  const answer = rustCheckAnswer(input.source, input.catalog, {
    languageVersion,
    ...(input.upgradingFrom !== undefined ? { upgradingFrom: input.upgradingFrom } : {}),
    ...(input.functions === true ? { functions: true } : {}),
  });
  throwIfBlocking(answer.diagnostics);
  return answer;
}

/** Each walk a function of the checked program makes from a connection, as
 *  its check answers them (`walks`), in the order the check typed them: a
 *  host reads which lookups its modules will be asked, and with
 *  `isPurePredicate` whether a hop's WHERE is handed to the module. None
 *  when it makes none. */
export function functionWalksOf(answer: CheckAnswer): FunctionWalk[] {
  return answer.walks === undefined ? [] : functionWalkSchema.array().parse(answer.walks);
}

/** MOVENG_CHECK for any blocking diagnostic: error severity, except the
 *  retirements a saved program may still run. */
export function throwIfBlocking(diagnostics: Diagnostic[]): void {
  const blocking = diagnostics.filter(
    (d) => (d.severity ?? 'error') === 'error' && !RETIRED_BUT_STILL_RUNNABLE.has(d.code),
  );
  if (blocking.length > 0) {
    throw new MovementEngineError(
      'MOVENG_CHECK',
      `the movement program failed checking:\n${blocking
        .map((d) => `  ${d.code} (line ${d.span.start.line}): ${d.message}`)
        .join('\n')}`,
      blocking,
    );
  }
}

// The check as data: the Rust checker's answer shape.
export type { CheckAnswer, LinkData, LinkedImportData, Stamp } from 'movement-lang';
