// The toolchain's proof: module code that uses the global `fetch` and
// `setTimeout`, as an adapter does, built into a component and called by both
// hosts. An envelope with a `url` fetches it (a POST of `body` when it has
// one), waits 50 ms and answers the response's body; one with `echo` answers
// at once, to time a bare call.
//
// A failure is answered as `{"error": message}`, as an adapter's error result
// is: an exception escaping `handle` traps the component, and the trap does
// not carry the exception's message to the host.

import { log } from 'lf:module/host@0.1.0';
import { installComponentGlobals } from '../../../../../packages/module-kit/component/globals';

installComponentGlobals();

export const adapter = {
  async handle(tenant: string, envelope: string): Promise<string> {
    const asked: { url?: string; body?: string; echo?: string } = JSON.parse(envelope);
    if (asked.url === undefined) return asked.echo ?? '';
    log('info', `${tenant} fetches ${asked.url}`);
    try {
      const response = await fetch(
        asked.url,
        asked.body === undefined ? undefined : { method: 'POST', headers: { 'content-type': 'application/json' }, body: asked.body },
      );
      const body = await response.text();
      await new Promise((done) => setTimeout(done, 50));
      return body;
    } catch (error) {
      return JSON.stringify({ error: error instanceof Error ? error.message : String(error) });
    }
  },
};
