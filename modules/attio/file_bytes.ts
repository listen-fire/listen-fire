// Where a component stops: the engine redeems a file through a Node stream, a
// file's bytes are held as a `Blob`, and an upload is a multipart body built
// with `FormData`. All three are made by `node_stream.ts`, which only the Node
// entry loads. The file bodies work will replace these with the host's own file
// door.

import type { ResolveFileRefResult } from 'movement-engine/public/adapter';

export const NO_FILE_BYTES_IN_A_COMPONENT = 'this module cannot move file bytes when it runs as a component yet, because only a Node process can hand a download through or build an upload.';

/** A file as the client takes it to upload. */
export type AttioUploadSource = ReadableStream | NodeJS.ReadableStream | Blob;

/** Reads the file once, and answers the form each attempt sends, since a name conflict sends it again under another name. */
export type AttioPrepareUpload = (file: AttioUploadSource) => Promise<(upload: { fileName: string; objectSlug: string; recordId: string }) => FormData>;

/** What only a Node process can do with file bytes. A component has none of it, and a file that needs it says so. */
export interface AttioNodeFileBytes {
  /** A download's web stream as the Node stream the engine redeems a file through. */
  handover(body: ReadableStream<Uint8Array>): ResolveFileRefResult['stream'];
  /** The bytes of a file as the client takes them to upload. */
  blobOf(bytes: Uint8Array, contentType: string): Blob;
  prepareUpload: AttioPrepareUpload;
}
