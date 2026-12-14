// A third-party limiter module for the tests: the limiter slot's methods
// (docs/contracts/limiter-slot.md) served as adapter protocol 2 over HTTP, on
// the socket listen-fire names (`MODULE_SOCKET`), over the TypeScript built-in
// (`MemoryLimiter`). It stands for a limiter shared by many hosts — Redis, a
// database — which is the same wire over other state. It refuses to be used
// before `limiter.open`, as a real one would. Started with `--silent`, it
// answers its manifest and never any limiter method, as a limiter whose
// database stopped answering does.

import { MemoryLimiter } from 'movement-engine/services/limiter/limiter';
import { heldUntil, wireGrant } from 'movement-engine/services/limiter/rpc_limiter';
import { SlotRefusal, serveSlot } from 'movement-engine/public/module-wire';

const limiter = new MemoryLimiter();
const silent = process.argv.includes('--silent');
let opened = false;

/** A throttle this module cannot read is the slot's `bad_request`, in the reader's words. */
function asBadRequest<T>(read: () => T): T {
  try {
    return read();
  } catch (error) {
    throw new SlotRefusal('bad_request', `limiter.throttle: ${error instanceof Error ? error.message : String(error)}`);
  }
}

void serveSlot({
  manifest: { protocolVersion: 2, name: 'acme_limits', kind: 'core', slot: 'limiter', methods: ['limiter.open', 'limiter.acquire', 'limiter.release', 'limiter.throttle'] },
  print: true,
  answer: async (method, params) => {
    if (silent) return new Promise<never>(() => undefined);
    if (method === 'limiter.open') {
      opened = true;
      return null;
    }
    if (!opened) throw new Error('open me with limiter.open first');
    switch (method) {
      case 'limiter.acquire':
        return wireGrant(await limiter.acquire(params as never));
      case 'limiter.release':
        await limiter.release(String(params.permit));
        return null;
      case 'limiter.throttle':
        await limiter.throttle(asBadRequest(() => heldUntil(params)));
        return null;
      default:
        throw new Error(`no method "${method}"`);
    }
  },
});
