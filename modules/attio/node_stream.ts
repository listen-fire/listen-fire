// The Node-only pieces of Attio's file bytes: a download is handed to the
// engine as a Node `Readable`, a file's bytes are a `Blob`, and an upload is a
// `FormData`. The component has none of this and does not import this file.

import { Readable } from 'node:stream';

import type { AttioNodeFileBytes, AttioPrepareUpload, AttioUploadSource } from './file_bytes';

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

async function blobOfSource(file: AttioUploadSource): Promise<Blob> {
  if (file instanceof Blob) return file;
  // A stream can be read once, so the name conflict retry reuses this Blob rather than reading the source again.
  const chunks: Uint8Array[] = [];
  const source: AsyncIterable<unknown> = 'getReader' in file ? chunksOf(file) : file;
  for await (const chunk of source) {
    if (chunk instanceof Uint8Array) chunks.push(chunk);
    else if (chunk instanceof ArrayBuffer) chunks.push(new Uint8Array(chunk));
    else throw new Error('Attio: a file to upload held a chunk that is not bytes.');
  }
  return new Blob(chunks);
}

const prepareUpload: AttioPrepareUpload = async (file) => {
  const blob = await blobOfSource(file);
  return ({ fileName, objectSlug, recordId }) => {
    const form = new FormData();
    form.append('file', blob, fileName);
    form.append('object', objectSlug);
    form.append('record_id', recordId);
    return form;
  };
};

export const nodeFileBytes: AttioNodeFileBytes = {
  handover: (body) => Readable.from(chunksOf(body)),
  blobOf: (bytes, contentType) => new Blob([bytes], { type: contentType }),
  prepareUpload,
};
