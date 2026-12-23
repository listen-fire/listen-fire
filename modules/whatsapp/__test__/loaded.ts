// A WhatsApp module loaded over a host that lends file streams, as the tests
// of the module's answers need it (the in-process loader of the kit takes a
// host that lends whole files, which a module that declares `files` is not).

import type { ModuleFileStreams } from 'module-kit/define';
import { lentContext, type ContextHost } from 'module-kit/in_process';
import { loadedModule, moduleManifest } from 'module-kit/manifest';

import type { whatsappModule } from '../index';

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
export function loadedWhatsapp(definition: typeof whatsappModule, host: Omit<ContextHost<ModuleFileStreams>, 'validateResults'> & { validateResults?: boolean }) {
  const ctx = lentContext({ validateResults: true, ...host });
  return { adapter: definition.create(ctx), manifest: moduleManifest(loadedModule(definition, ctx)) };
}

export function isChunks(value: unknown): value is AsyncIterable<Uint8Array> {
  return typeof value === 'object' && value !== null && typeof Reflect.get(value, Symbol.asyncIterator) === 'function';
}

/** What a component's fetch does with a request body that is a function opening a source: it opens it and sends every chunk. The standard fetch type has no such body, so it is read off the init as it is. Answers the bytes sent. */
export async function sentBody(init: object | undefined): Promise<Uint8Array[]> {
  const body: unknown = init === undefined ? undefined : Reflect.get(init, 'body');
  const opened: unknown = typeof body === 'function' ? Reflect.apply(body, undefined, []) : body;
  const chunks: Uint8Array[] = [];
  if (isChunks(opened)) {
    for await (const chunk of opened) chunks.push(chunk);
  } else if (opened instanceof Uint8Array) {
    chunks.push(opened);
  }
  return chunks;
}
