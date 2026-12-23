// What a step's call to a module carries: what the run may still spend when the call is made. Every
// envelope sent inside the call carries it as `budget` (`remainingMicrodollars: null` when the run has no cap),
// as listen-fire's host sends it (`crates/lf/src/protocol.rs` `request_body`); a call made outside a step (a poll,
// a listen's judging, a catalog read) carries none. The figure is the step's, fixed when the call starts: the
// module's kit takes what its own earlier asks cost off it, and the host's door keeps no account of a run.

import { AsyncLocalStorage } from 'node:async_hooks';

import type { WireBudgetShape } from 'engine-contracts';

// One holder per process, however many copies of this package are loaded: the engine that sets the figure
// and the host that reads it may resolve different installs. The holder is found by a key in the registry
// of symbols; its `shape` names the holder's form, so a copy of another form refuses to load rather than run
// with no budget. Raise SHAPE when the holder's form changes.
const HOLDER = Symbol.for('@listen-fire/module-runtime step call budget');
const SHAPE = 1;

type Holder = { shape: typeof SHAPE; budgets: AsyncLocalStorage<WireBudgetShape> };

function holder(): Holder {
  const registry: Record<symbol, unknown> = globalThis;
  const found = registry[HOLDER];
  if (found === undefined) {
    const made: Holder = { shape: SHAPE, budgets: new AsyncLocalStorage<WireBudgetShape>() };
    registry[HOLDER] = made;
    return made;
  }
  const shape = typeof found === 'object' && found !== null && 'shape' in found ? found.shape : undefined;
  if (shape === SHAPE && typeof found === 'object' && found !== null && 'budgets' in found && found.budgets instanceof AsyncLocalStorage) {
    return { shape, budgets: found.budgets };
  }
  throw new Error(
    `@listen-fire/module-runtime: this copy's step call budget has shape ${SHAPE}, and a copy loaded before it has shape ${String(shape)}; install one version of @listen-fire/module-runtime`,
  );
}

const { budgets } = holder();

/** Runs `call` as a step of a run calls a module: every envelope it sends carries `budget`. */
export function inStepCall<T>(budget: WireBudgetShape, call: () => T): T {
  return budgets.run({ remainingMicrodollars: budget.remainingMicrodollars }, call);
}

/** The budget the step's call being made carries, or undefined outside one. Read it before the call enters a component, whose runtime resumes calls on a loop no async context follows. */
export function stepCallBudget(): WireBudgetShape | undefined {
  return budgets.getStore();
}
