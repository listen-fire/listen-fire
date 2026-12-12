// The globals module code expects and componentize-qjs (QuickJS) lacks, over
// the component's own imports: `fetch` over `wasi:http` (the host checks each
// request against the module's allowed hosts), `setTimeout`/`clearTimeout`
// over `wasi:clocks`, `console` over the host's `log`, `TextEncoder` and
// `TextDecoder` (`web.ts`), `URL` and `URLSearchParams` (core-js's standard
// ones, installed as this file loads), and `crypto.getRandomValues`,
// `crypto.randomUUID` and `Math.random` over `wasi:random` (`random.ts`).
//
// Module code that builds a `TextEncoder` as it loads needs these before it
// loads: a component's own file imports `install.ts` first.

// The imports' declarations come along into any program that loads this
// file, a module's own type check among them. Without `preserve`, the
// published declarations would drop the reference.
/// <reference path="./wasi.ts" preserve="true" />

import 'core-js/web/url';
import 'core-js/web/url-search-params';

import { log } from 'lf:module/host@0.1.0';
import { Fields, Request, Response } from 'wasi:http/types@0.3.0';
import { send } from 'wasi:http/client@0.3.0';
import { waitFor } from 'wasi:clocks/monotonic-clock@0.3.0';
import { getRandomBytes } from 'wasi:random/random@0.3.0';

import { ComponentCrypto, componentMathRandom, tellHostCalls } from './random';
import { ComponentTextDecoder, ComponentTextEncoder, componentConsole, componentFetch, componentTimers, type ComponentIntrinsics } from './web';

function isIntrinsics(value: unknown): value is ComponentIntrinsics {
  if (typeof value !== 'object' || value === null) return false;
  const stream: unknown = Reflect.get(value, 'Stream');
  const future: unknown = Reflect.get(value, 'Future');
  return (
    typeof stream === 'function' &&
    typeof Reflect.get(stream, 'U8') === 'number' &&
    typeof future === 'function' &&
    typeof Reflect.get(future, 'from') === 'function' &&
    typeof Reflect.get(future, 'RESULT_OPTION_OTHER_ERROR_CODE') === 'number' &&
    typeof Reflect.get(future, 'RESULT_VOID_ERROR_CODE') === 'number'
  );
}

function intrinsics(): ComponentIntrinsics {
  const wit: unknown = Reflect.get(globalThis, 'wit');
  if (!isIntrinsics(wit)) {
    throw new Error('installComponentGlobals runs only inside a component built by componentize-qjs against lf:module (no `wit` streams and futures here)');
  }
  return wit;
}

/** Sets the globals above for the component's module code. */
export function installComponentGlobals(): void {
  const wit = intrinsics();
  // The runtime refuses a wait outside a call the host made ("operation
  // requires an active async call"), as it does a `setTimeout` as the module
  // loads, so a wait of no time tells the two apart.
  tellHostCalls(() => {
    try {
      waitFor(0n).catch(() => undefined);
      return true;
    } catch {
      return false;
    }
  });
  const timers = componentTimers(waitFor);
  // Reflect.set, not assignment: these are the subsets in `web.ts`, not the
  // DOM's, which the type checker knows.
  Reflect.set(globalThis, 'fetch', componentFetch({ Fields, Request, Response, send, wit }));
  Reflect.set(globalThis, 'setTimeout', timers.setTimeout);
  Reflect.set(globalThis, 'clearTimeout', timers.clearTimeout);
  Reflect.set(globalThis, 'console', componentConsole(log));
  Reflect.set(globalThis, 'TextEncoder', ComponentTextEncoder);
  Reflect.set(globalThis, 'TextDecoder', ComponentTextDecoder);
  Reflect.set(globalThis, 'crypto', new ComponentCrypto(getRandomBytes));
  // QuickJS's own is seeded once as the component is built, so every
  // instance of one build would draw the same numbers.
  Reflect.set(Math, 'random', componentMathRandom(getRandomBytes));
}
