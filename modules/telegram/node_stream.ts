// The Node-only piece of Telegram's file bytes: the engine redeems a file
// through a Node `Readable`. The component has none of this and does not import
// this file.

import { Readable } from 'node:stream';

import type { NodeFileBytes } from './telegram_module';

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
};
