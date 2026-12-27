// The engine's run entry: run a movement, resume a parked one, settle a race
// frame. Each opens one segment (`inRunContext`) and
// runs it on the Rust engine (rust_engine.ts). The engine runs a pin that
// shares this release's compatibility key; any other is refused at the
// entry, by name, with the remedy. Saved movements of an older language run
// where they were saved, on a platform that keeps an engine for them.

import { LANGUAGE_VERSION, languageVersionDiagnostic } from 'movement-lang';
import { refuseUnsupportedParkStateVersion, type RunInput, type SettleRaceInput } from 'engine-contracts';

import { MovementEngineError, MovementRunFailed, PARKED_ON_TYPESCRIPT } from './errors';
import type { EngineHost } from './host';
import { withIsoEvent } from './host_adapter';
import { checkPinnedInRust, type CheckCacheSlot, type CheckInput } from './program_check';
import { refuseUnreadableReadsReturned } from './returned_depth';
import { checkBeforeRustSegment, resumeSegmentInRust, runSegmentInRust, settleSegmentInRust } from './rust_engine';
import { rustRunStats } from './rust_stats';
import type { MovementRunResult, ResumeMovementInput, RunMovementInput } from './run_types';
import { inRunContext } from './segment_context';

export async function runMovement(given: RunMovementInput): Promise<MovementRunResult> {
  const input = withIsoEvent(given);
  refuseEarlierPin(input);
  refuseUnreadableReadsReturned(input.readsReturned);
  // The program is checked here, by the Rust checker, before its segment
  // opens, so a program that fails its check makes no host request. The
  // engine then checks it again itself (`nativeCheck`), its stamps and import
  // link that check's; the host is never asked. A host that keeps checks
  // (`keptChecks`) is not checked again for a program that passed this same
  // check before.
  // A host that keeps checks hands the segment the kept answer of that
  // check (`checkCache`), and the engine checks nothing.
  const checkCache = checkBeforeRustSegment(input, (): CheckCacheSlot | undefined => {
    const check = checkInputOf(input);
    if (input.keptChecks === undefined) {
      rustRunStats.checkedBefore += 1;
      checkPinnedInRust(check);
      return input.checkCache;
    }
    if (input.keptChecks.check(check)) rustRunStats.keptChecks += 1;
    else rustRunStats.checkedBefore += 1;
    return input.checkCache ?? input.keptChecks.slotFor(check);
  });
  const handed = checkCache !== undefined ? { ...input, checkCache } : input;
  return inRunContext(handed, (context) => runSegmentInRust({ input: handed, context, checkedBefore: true }));
}

/**
 * Resume a parked movement run forward from its parked leaf. The `source` MUST
 * be the version-pinned source the run parked against, so every lexical
 * address is byte-identical.
 *
 * A resume is checked by the engine alone (`nativeCheck`): it reads the
 * parked state, so it holds the run only to the code it can still reach and
 * reads the libraries the park pinned. A check here of the whole text
 * against the team's catalog would refuse runs the engine accepts.
 */
export async function resumeMovement(given: ResumeMovementInput): Promise<MovementRunResult> {
  const input = withIsoEvent(given);
  refuseUnsupportedParkStateVersion(input.state.version);
  refuseEarlierPin(input);
  return inRunContext(input, (context) => resumeSegmentInRust({ input, context, checkedBefore: false }));
}

/**
 * Settle a race frame whose branches completed under batch resume: called by
 * the await-resume worker once per deferred frame after the whole batch pass.
 * Checked by the engine alone, as a resume is.
 */
export async function settleRaceFrame(given: SettleRaceInput & { host: EngineHost }): Promise<MovementRunResult> {
  const input = withIsoEvent(given);
  refuseUnsupportedParkStateVersion(input.state.version);
  refuseEarlierPin(input);
  return inRunContext(input, (context) => settleSegmentInRust({ input, context, checkedBefore: false }));
}

/**
 * A run pinned to a language this release does not read is refused, by the
 * pin's standing. A run the TypeScript engine parked (under the retired
 * MOVEMENT_ENGINE_V5_ON_TS switch) has no engine to resume on.
 */
function refuseEarlierPin(input: RunInput & { parkedOnEngine?: 'ts' | 'rust' }): void {
  const languageVersion = input.languageVersion ?? LANGUAGE_VERSION;
  const refusal = languageVersionDiagnostic(languageVersion);
  if (refusal !== undefined) throw new MovementEngineError('MOVENG_LANGUAGE_VERSION', refusal.message);
  if (input.parkedOnEngine === 'ts') {
    throw new MovementEngineError(
      'MOVENG_UNSUPPORTED',
      `this run is pinned to language ${languageVersion}, which runs only on the Rust engine, but the TypeScript engine parked it: it cannot resume`,
      { reason: PARKED_ON_TYPESCRIPT },
    );
  }
}

/** What the check reads of a run's input. */
export function checkInputOf(input: RunInput): CheckInput {
  return {
    source: input.source,
    catalog: input.catalog,
    ...(input.languageVersion !== undefined ? { languageVersion: input.languageVersion } : {}),
  };
}
