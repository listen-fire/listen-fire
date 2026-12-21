// A file a write is handed at its url (one that carries only a link) is
// fetched whole and uploaded; a file listen-fire holds is streamed from the
// host's file store instead (`drive/write.ts`).

import type { FileRef } from 'movement-engine/public/adapter';

import { WriteNotAppliedError } from 'module-kit/write_outcome';

/** The bytes of a file a write was handed, fetched at its url. A url on a
 *  host the module did not name fails here, by name, before anything reaches
 *  Drive. */
export async function readFileAtUrl(fetcher: typeof fetch, ref: FileRef & { url: string }): Promise<Uint8Array> {
  const response = await fetcher(ref.url).catch((error: unknown) => {
    const why = error instanceof Error ? error.message : String(error);
    throw new WriteNotAppliedError(`the file${ref.name !== undefined ? ` '${ref.name}'` : ''} could not be fetched from its url: ${why}. This module asks for www.googleapis.com, sheets.googleapis.com and the host of a base URL given to it.`, { cause: error });
  });
  if (!response.ok) {
    throw new WriteNotAppliedError(`the file${ref.name !== undefined ? ` '${ref.name}'` : ''} could not be fetched from its url (status ${response.status})`);
  }
  return new Uint8Array(await response.arrayBuffer());
}
