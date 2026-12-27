// What the Rust engine did in this process, counted where the TypeScript
// side hands it work (rust_engine.ts). Its own module, importing nothing: the
// system stats route reads it without loading the engine.

/**
 * What happened to each Rust segment in this process:
 *
 * - `segments`: segments the Rust engine started (to their end, their own
 *   failure, or a refusal);
 * - `unsupported`: segments that failed because the engine (or the shim, on
 *   its behalf) would not run them, by reason. A program the checker passed
 *   should never land here: each count is a checker or engine bug;
 * - `endedAtCheck`: runs that failed their check (`MOVENG_PARSE`,
 *   `MOVENG_CHECK`, `MOVENG_LANGUAGE_VERSION`) before a segment opened, with
 *   no host request made;
 * - `keptChecks`: runs whose check before the segment a kept pass answered
 *   (`RunMovementInput.keptChecks`), the checker not asked;
 * - `checkedBefore`: runs whose check before the segment the checker made
 *   (no kept pass answered it, or the host keeps none);
 * - `engineChecks`: segments whose host keeps checks (`checkCache`), by how
 *   the engine came by its check's answer: the kept one (`cached`), a check
 *   of the whole text (`whole`), a resume's check of only the code still
 *   ahead (`stillAhead`), or the host's (`host`);
 * - `failedCheckMidRun`: segments that passed their check, ran, and then
 *   failed a check mid-run (`check.compatible`, an `IS <Decl>` test);
 * - `shimFaults`: segments that ended in a fault of the shim's own
 *   (`RustShimError`);
 * - `hostCalls`: the host calls segments made, by `family.method`.
 */
export const rustRunStats: {
  segments: number;
  unsupported: Record<string, number>;
  endedAtCheck: number;
  keptChecks: number;
  checkedBefore: number;
  engineChecks: Record<CheckMade, number>;
  failedCheckMidRun: number;
  shimFaults: number;
  hostCalls: Record<string, number>;
} = {
  segments: 0,
  unsupported: {},
  endedAtCheck: 0,
  keptChecks: 0,
  checkedBefore: 0,
  engineChecks: noEngineChecks(),
  failedCheckMidRun: 0,
  shimFaults: 0,
  hostCalls: {},
};

/** How a segment came by its check's answer (`done.check`,
 *  crates/movement-engine/src/check_cache.rs `CheckMade`). */
export type CheckMade = 'cached' | 'whole' | 'stillAhead' | 'host';

function noEngineChecks(): Record<CheckMade, number> {
  return { cached: 0, whole: 0, stillAhead: 0, host: 0 };
}

export function resetRustRunStats(): void {
  rustRunStats.segments = 0;
  rustRunStats.unsupported = {};
  rustRunStats.endedAtCheck = 0;
  rustRunStats.keptChecks = 0;
  rustRunStats.checkedBefore = 0;
  rustRunStats.engineChecks = noEngineChecks();
  rustRunStats.failedCheckMidRun = 0;
  rustRunStats.shimFaults = 0;
  rustRunStats.hostCalls = {};
}

// ── Which engine ran a run ────────────────────────────────────────────────────

/** The engine that ran one segment of a run. A resume reads it back
 *  (`parkedOnEngine`) to refuse a current park the TypeScript engine
 *  wrote. */
export interface RunEngineRecord {
  runId: string;
  engine: 'ts' | 'rust';
}

let runEngineRecorder: ((record: RunEngineRecord) => void) | undefined;

/** The host installs where a decision goes (the run row); the engine writes
 *  no rows of its own, so with none installed a decision goes nowhere. */
export function setRunEngineRecorder(recorder: ((record: RunEngineRecord) => void) | undefined): void {
  runEngineRecorder = recorder;
}

export function recordRunEngine(record: RunEngineRecord): void {
  runEngineRecorder?.(record);
}
