// What the runtime does with a wait that the kit's check of "inside a call the
// host made" relies on: as the module loads, and inside a call. The report says
// what each did.
import { waitFor } from 'wasi:clocks/monotonic-clock@0.3.0';
import { report } from './shared';

function describeWait(): string {
  try {
    const wait: unknown = waitFor(0n);
    return wait instanceof Promise ? 'answered a Promise' : `answered ${typeof wait}`;
  } catch (error) {
    return `threw ${error instanceof Error ? `${error.constructor.name}: ${error.message}` : String(error)}`;
  }
}

report.loadWait = describeWait();
// A callback scheduled as the module loads runs once the first call has started.
Promise.resolve().then(async () => {
  try {
    const wait: unknown = waitFor(0n);
    await wait;
    report.callWait = wait instanceof Promise ? 'answered a Promise, which resolved' : `answered ${typeof wait}`;
  } catch (error) {
    report.callWait = `threw ${error instanceof Error ? `${error.constructor.name}: ${error.message}` : String(error)}`;
  }
});
export { adapter } from './shared';
