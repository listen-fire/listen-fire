// A Slack module loaded over a host that lends file streams, as the tests of
// the module's answers need it (the in-process loader of the kit takes a host
// that lends whole files, which a module that declares `files` is not).

import type { ModuleFileStreams } from 'module-kit/define';
import { lentContext, type ContextHost } from 'module-kit/in_process';
import { loadedModule, moduleManifest } from 'module-kit/manifest';

import type { slackModule } from '../index';

/** Files that move nothing: the test that needs a file lends its own. */
export function refusingStreams(reason: string): ModuleFileStreams {
  return {
    async put() {
      throw new Error(reason);
    },
    async *read() {
      throw new Error(reason);
    },
  };
}

/** Results are checked against their schemas, as in production; a test that must hand back a result off its schema says so with `validateResults: false` and why. */
export function loadedSlack(definition: typeof slackModule, host: Omit<ContextHost<ModuleFileStreams>, 'validateResults'> & { validateResults?: boolean }) {
  const ctx = lentContext({ validateResults: true, ...host });
  return { adapter: definition.create(ctx), manifest: moduleManifest(loadedModule(definition, ctx)) };
}

export function isChunks(value: unknown): value is AsyncIterable<Uint8Array> {
  return typeof value === 'object' && value !== null && typeof Reflect.get(value, Symbol.asyncIterator) === 'function';
}

/** A fetch that sends a body given as a function that opens a source, as a component's fetch does; the standard fetch takes a stream. */
export const sendingFetch: typeof fetch = (input, init) => {
  const body: unknown = init === undefined ? undefined : Reflect.get(init, 'body');
  if (typeof body !== 'function') return fetch(input, init);
  const opened: unknown = Reflect.apply(body, undefined, []);
  if (!isChunks(opened)) throw new Error('the test fetch was given a body it cannot send');
  const chunks = opened[Symbol.asyncIterator]();
  const stream = new ReadableStream<Uint8Array>({
    async pull(controller) {
      const next = await chunks.next();
      if (next.done === true) controller.close();
      else controller.enqueue(next.value);
    },
  });
  return fetch(input, Object.assign({}, init, { body: stream, duplex: 'half' }));
};
