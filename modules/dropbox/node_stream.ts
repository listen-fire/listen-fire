// The one Node-only piece of Dropbox: the engine redeems a file through a Node
// `Readable`, so a module served by Node turns the download's web stream into
// one. The component cannot, and does not import this file.

import { Readable } from 'node:stream';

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

export function nodeStreamOf(body: ReadableStream<Uint8Array>): Readable {
  return Readable.from(chunksOf(body));
}
