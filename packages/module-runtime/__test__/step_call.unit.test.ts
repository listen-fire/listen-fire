// The step call's budget is one per process: a product and a module that load two copies of this package
// (two installs, or a workspace alias beside the published name) must still hand the figure from the
// engine that sets it to the host that reads it, or a capped run passes its cap with no error.

import type * as StepCall from '../step_call';

const HOLDER = Symbol.for('@listen-fire/module-runtime step call budget');

function freshCopy(): typeof StepCall {
  let copy: typeof StepCall | undefined;
  jest.isolateModules(() => {
    copy = jest.requireActual<typeof StepCall>('../step_call');
  });
  return copy!;
}

afterEach(() => {
  delete (globalThis as Record<symbol, unknown>)[HOLDER];
});

describe('the step call budget, with two copies of the package loaded', () => {
  it('reaches the copy that reads it from the copy that sets it', async () => {
    const engines = freshCopy();
    const hosts = freshCopy();
    expect(engines).not.toBe(hosts);

    const read = await engines.inStepCall({ remainingMicrodollars: 7 }, async () => {
      await Promise.resolve();
      return hosts.stepCallBudget();
    });

    expect(read).toEqual({ remainingMicrodollars: 7 });
    expect(hosts.stepCallBudget()).toBeUndefined();
  });

  it('keeps two calls side by side apart across the copies', async () => {
    const engines = freshCopy();
    const hosts = freshCopy();
    const reads = await Promise.all(
      [10, 1000].map((remainingMicrodollars) =>
        engines.inStepCall({ remainingMicrodollars }, async () => {
          await new Promise((resolve) => setTimeout(resolve, remainingMicrodollars === 10 ? 5 : 0));
          return hosts.stepCallBudget();
        }),
      ),
    );
    expect(reads).toEqual([{ remainingMicrodollars: 10 }, { remainingMicrodollars: 1000 }]);
  });

  it('refuses to load beside a copy whose holder has another shape, naming both shapes', () => {
    (globalThis as Record<symbol, unknown>)[HOLDER] = { shape: 2, budgets: {} };
    expect(() => freshCopy()).toThrow(
      "@listen-fire/module-runtime: this copy's step call budget has shape 1, and a copy loaded before it has shape 2; install one version of @listen-fire/module-runtime",
    );
  });
});
