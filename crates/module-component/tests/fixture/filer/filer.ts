// A raw component of the `adapter-component-files` and `adapter-component-state-files` worlds
// (one source, built twice by build.mjs). Each envelope is `{ op }`, answered `ok:<value>` or
// `err:<the host's text>`:
// - `put`: stores five bytes through the handle's `put`;
// - `read`: reads the file `{"id":"f-1"}` through the handle's `read`;
// - `get` `key`, `set` `key` `value`: the state functions the handle also has;
// - `echo`: answers at once, touching nothing.

import { installComponentGlobals } from '../../../../../packages/module-kit/component/globals';
import { put, read } from 'lf:module/call-files@0.1.0';
import type { CallCtx } from '../../../../../packages/module-kit/component/state';

installComponentGlobals();

async function attempt(run: () => Promise<unknown>): Promise<string> {
  try {
    return `ok:${await run()}`;
  } catch (error) {
    return `err:${error instanceof Error ? error.message : String(error)}`;
  }
}

// The build tool lowers an async generator to the parameter's own stream type; a stream made with
// `wit.Stream` traps in this position.
async function* body() {
  yield new TextEncoder().encode('hello');
}

export const scopedAdapter = {
  async handle(cx: CallCtx, _tenant: string, envelope: string): Promise<string> {
    const asked: { op: string; key?: string; value?: string } = JSON.parse(envelope);
    switch (asked.op) {
      case 'put':
        return attempt(() => put(cx, 'hello.txt', 'text/plain', 5n, body()));
      case 'read':
        return attempt(() => read(cx, '{"id":"f-1"}'));
      case 'get':
        return attempt(async () => (await cx.get(asked.key ?? 'k')) ?? '(unset)');
      case 'set':
        return attempt(() => cx.set(asked.key ?? 'k', asked.value ?? 'null'));
      case 'echo':
        return 'echo';
      default:
        return `unknown op ${asked.op}`;
    }
  },
};
