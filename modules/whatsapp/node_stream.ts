// The Node-only pieces of WhatsApp's file bytes: the engine redeems a file
// through a Node `Readable`, and a media upload is a multipart body built with
// `FormData`. The engine's named refusal of a handle is here too: the module that
// carries it loads code that needs Node. The component has none of this and does
// not import this file.

import { Readable } from 'node:stream';

import { FileOutsideTeamError } from 'movement-engine/public/files';

import type { NodeFileBytes } from './whatsapp_module';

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
  handover: {
    stream: (body) => Readable.from(chunksOf(body)),
    refuseHandle: (named) => new FileOutsideTeamError('handle', named),
  },
  uploadBody: ({ fields, file }) => {
    const form = new FormData();
    for (const [name, value] of Object.entries(fields)) form.append(name, value);
    form.append('file', new Blob([file.bytes], { type: file.mimeType }), file.filename);
    return form;
  },
};
