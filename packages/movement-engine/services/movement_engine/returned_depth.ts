// How deep a value a function returned may nest for `runMovement` to hand it
// back as `returned`. A value nested deeper is not handed over: the run
// completes and `returnedUnwritable` says why.

export const RETURNED_DEPTH_ENV_VAR = 'MOVEMENT_MAX_RETURNED_DEPTH';

// The depth past which the engine itself refuses to read JSON (env.rs, "refuses
// JSON nested past 128"), so a value returned deeper could not be handed back in either.
export const DEFAULT_MAX_RETURNED_DEPTH = 128;

// The WebAssembly engine writes a returned value as text one stack frame a level, and V8's
// stack holds about 870 levels of maps; 500 leaves room under that.
export const LARGEST_MAX_RETURNED_DEPTH = 500;

/** The depth, or the default when unset. Throws on a value that is set but is
 *  not a whole number from 1 to 500. */
export function parseMaxReturnedDepth(raw: string | undefined): number {
  if (raw === undefined || raw.trim() === '') return DEFAULT_MAX_RETURNED_DEPTH;
  const depth = Number(raw.trim());
  if (!Number.isInteger(depth) || depth <= 0) {
    throw new Error(
      `${RETURNED_DEPTH_ENV_VAR}="${raw}" is not a positive whole number. ` +
        `Set it to how many levels deep a returned value may nest (e.g. ${RETURNED_DEPTH_ENV_VAR}=${DEFAULT_MAX_RETURNED_DEPTH}), ` +
        `or leave it unset for the default of ${DEFAULT_MAX_RETURNED_DEPTH}.`,
    );
  }
  if (depth > LARGEST_MAX_RETURNED_DEPTH) {
    throw new Error(
      `${RETURNED_DEPTH_ENV_VAR}="${raw}" is more than ${LARGEST_MAX_RETURNED_DEPTH}, the largest it can be set to: ` +
        'the WebAssembly engine cannot write a returned value nested deeper than that.',
    );
  }
  return depth;
}

/** Boot: refuse a depth set to nonsense, rather than letting the first run find out. */
export function assertMaxReturnedDepthConfigured(env: NodeJS.ProcessEnv = process.env): void {
  parseMaxReturnedDepth(env[RETURNED_DEPTH_ENV_VAR]);
}

/** Read per call so ops (and tests) can move it without a restart. */
export function maxReturnedDepth(): number {
  return parseMaxReturnedDepth(process.env[RETURNED_DEPTH_ENV_VAR]);
}

/** `readsReturned` is true, false or absent: any other value (`1`, `"yes"`)
 *  would read as not asked, so it is refused by name. */
export function refuseUnreadableReadsReturned(readsReturned: unknown): void {
  if (readsReturned === undefined || typeof readsReturned === 'boolean') return;
  throw new Error(`readsReturned must be true or false, and it is ${JSON.stringify(readsReturned) ?? typeof readsReturned}`);
}
