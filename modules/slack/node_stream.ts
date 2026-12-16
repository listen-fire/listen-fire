// The Node-only piece of Slack's file bytes: the engine redeems a file through
// a Node `Readable`, and a host that gives the module a file's bytes hands them
// over as a `Buffer`. The component has none of this and does not import this
// file.

import { Readable } from 'node:stream';

import type { FileRef } from 'movement-engine/public/adapter';
import type { ModuleContext } from 'module-kit/define';

import { readFileFromContext } from './slack_module';

/** What only a Node process can do with a download: hand the engine a Node stream. The component has none of it. */
export interface NodeFileHandover {
  stream(body: ReadableStream<Uint8Array>): Readable;
}

/** What only a Node process can do with file bytes. The component has none of it, and a download says so. */
export interface NodeFileBytes {
  handover: NodeFileHandover;
  /** The bytes of a file value as a Node `Buffer`, the form a Node host has always been handed. */
  readFile: (ref: FileRef, ctx: ModuleContext) => Promise<{ body: Buffer; contentType?: string }>;
}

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
