// The toolchain's proof: module code that uses the global `fetch` and
// `setTimeout`, as an adapter does, built into a component and called by both
// hosts. An envelope with a `url` fetches it (a POST of `body` when it has
// one, through module-kit's `retryingFetch` when `retrying`), waits 50 ms and
// answers the response's body; one with `echo` answers at once, to time a bare
// call. One with `config` answers the base URL the host lends it; one with
// `loop` never answers, one with `spinwait` computes 50 ms then waits 1 ms, for
// ever, logging each round, and one with `trap` crashes the instance. One with
// `after` waits that many ms before it fetches its `url`. One with
// `count` answers how many `count` calls this instance has taken. Its requests
// name their call when the host lends one (`component/call.ts`), as module-kit's
// `ctx.fetch` does; `untagged` sends one that does not. One with `fan` sends that many requests to its `url`
// at once and answers their bodies joined.
//
// A failure is answered as `{"error", "code", "attempts"}`, as an adapter's
// error result is: an exception escaping `handle` traps the component, and the
// trap does not carry the exception's message to the host.

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { fetchAs, takeHostPart } from '../../../../../packages/module-kit/component/call';
import { installComponentGlobals } from '../../../../../packages/module-kit/component/globals';
import { retryingFetch } from '../../../../../packages/module-kit/retry_fetch';

installComponentGlobals();

let counts = 0;

export const adapter = {
  async handle(tenant: string, envelope: string): Promise<string> {
    const asked: {
      url?: string;
      body?: string;
      retrying?: boolean;
      untagged?: boolean;
      echo?: string;
      config?: boolean;
      loop?: boolean;
      spinwait?: boolean;
      trap?: boolean;
      count?: boolean;
      after?: number;
      fan?: number;
    } = JSON.parse(envelope);
    const part = takeHostPart(asked);
    if (asked.count) return String(++counts);
    if (asked.config) return (part !== undefined ? part.baseUrlOverride : baseUrlOverride()) ?? '(none)';
    if (asked.trap) throw new Error('hello was told to crash');
    // eslint-disable-next-line no-empty
    while (asked.loop) {}
    for (let round = 0; asked.spinwait; round += 1) {
      const until = Date.now() + 50;
      // eslint-disable-next-line no-empty
      while (Date.now() < until) {}
      log('info', `spinwait round ${round}`);
      await new Promise((waited) => setTimeout(waited, 1));
    }
    if (asked.url === undefined) return asked.echo ?? '';
    if (asked.after !== undefined) await new Promise((waited) => setTimeout(waited, asked.after));
    log('info', `${tenant} fetches ${asked.url}`);
    let attempts = 0;
    const own = part === undefined || asked.untagged ? fetch : fetchAs(part.call, fetch);
    const counted: typeof fetch = (input, init) => {
      attempts++;
      return own(input, init);
    };
    const send = asked.retrying ? retryingFetch(counted) : counted;
    try {
      if (asked.fan !== undefined) {
        // `fan` requests at once, answered together: the call's own concurrency.
        const url = asked.url;
        const bodies = await Promise.all(Array.from({ length: asked.fan }, async () => (await send(url)).text()));
        return bodies.join(',');
      }
      const response = await send(
        asked.url,
        asked.body === undefined ? undefined : { method: 'POST', headers: { 'content-type': 'application/json' }, body: asked.body },
      );
      const body = await response.text();
      await new Promise((done) => setTimeout(done, 50));
      return body;
    } catch (error) {
      const code: unknown = typeof error === 'object' && error !== null ? Reflect.get(error, 'code') : undefined;
      return JSON.stringify({ error: error instanceof Error ? error.message : String(error), code, attempts });
    }
  },
};
