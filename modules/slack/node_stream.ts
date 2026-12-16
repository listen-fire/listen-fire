// The Node-only piece of Slack's file bytes: the engine redeems a file through
// a Node `Readable`, and a host that gives the module a file's bytes hands them
// over as a `Buffer`. The component has none of this and does not import this
// file.

import { Readable } from 'node:stream';

import type { ModuleContext } from 'module-kit/define';

import type { NodeFileBytes } from './slack_module';
import { readFileFromContext } from './slack_module';

async function* chunksOf(body: ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  const reader = body.getReader();
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      yield value;
    }
  } finally {
    await reader.cancel().catch(() => undefined);
  }
}

export const nodeFileBytes: NodeFileBytes = {
  handover: { stream: (body) => Readable.from(chunksOf(body)) },
  readFile: async (ref, ctx: ModuleContext) => {
    const { body, contentType } = await readFileFromContext(ref, ctx);
    return { body: Buffer.from(body), ...(contentType !== undefined ? { contentType } : {}) };
  },
};
