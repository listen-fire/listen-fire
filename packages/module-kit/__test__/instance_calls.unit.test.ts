// An instance's clock waits hold the process open only while a call runs: a module cannot cancel a
// wait it abandoned, so the wait runs out unseen, and it must not keep a finished embedder alive.

import { InstanceCalls, type ComponentCall } from '../component_imports';

const aCall: ComponentCall = { fetch, signal: new AbortController().signal, lent: [], log: { warn: () => undefined } };
const refedTimers = () => process.getActiveResourcesInfo().filter((kind) => kind === 'Timeout').length;

describe('InstanceCalls.sleep', () => {
  it('holds the process open while a call runs, and lets go of it when the last call ends', async () => {
    const calls = new InstanceCalls();
    const before = refedTimers();
    calls.begin('a', aCall);
    void calls.sleep(60_000);
    expect(refedTimers()).toBe(before + 1);
    calls.begin('b', aCall);
    calls.end('a');
    expect(refedTimers()).toBe(before + 1);
    calls.end('b');
    expect(refedTimers()).toBe(before);
  });

  it('does not hold the process open when no call runs, and holds it again for the next call', () => {
    const calls = new InstanceCalls();
    const before = refedTimers();
    void calls.sleep(60_000);
    expect(refedTimers()).toBe(before);
    calls.begin('a', aCall);
    expect(refedTimers()).toBe(before + 1);
    calls.end('a');
  });

  it('still fires an unreferenced wait', async () => {
    const calls = new InstanceCalls();
    await calls.sleep(5);
  });
});
