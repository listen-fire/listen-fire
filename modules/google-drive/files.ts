// A file's bytes are not moved by the module yet: its host lends it no file
// store. A file at a url is fetched and uploaded, and text given as `File` or
// `Content` is uploaded as it always was; a file listen-fire holds (one
// another module read, or one a program made) is refused before anything is
// sent, and so is a read of a Drive file's bytes. Both refuse in the same
// words.

import type { FileRef } from 'movement-engine/public/adapter';

import { WriteNotAppliedError } from 'module-kit/write_outcome';

export const GOOGLE_DRIVE_FILES_UNSUPPORTED =
  'The Google Drive module does not move file bytes yet: it cannot read the bytes of a Drive file, and it cannot upload a file listen-fire holds. ' +
  'Upload text as Content (a Google Doc) or as File given as text, or give the file at its url.';

/** The bytes of a file a write was handed, fetched at its url; any other
 *  file is refused, and nothing was sent. The host lets a request go only to
 *  the module's declared hosts and the base URL's host, so a url on any other
 *  host fails here, by name, before anything reaches Drive. */
export async function readFileAtUrl(fetcher: typeof fetch, ref: FileRef): Promise<Uint8Array> {
  if (typeof ref.url !== 'string') throw new WriteNotAppliedError(GOOGLE_DRIVE_FILES_UNSUPPORTED);
  const response = await fetcher(ref.url).catch((error: unknown) => {
    const why = error instanceof Error ? error.message : String(error);
    throw new WriteNotAppliedError(`the file${ref.name !== undefined ? ` '${ref.name}'` : ''} could not be fetched from its url: ${why}. A url is fetched only from www.googleapis.com, sheets.googleapis.com and the host of a base URL given to the module.`, { cause: error });
  });
  if (!response.ok) {
    throw new WriteNotAppliedError(`the file${ref.name !== undefined ? ` '${ref.name}'` : ''} could not be fetched from its url (status ${response.status})`);
  }
  return new Uint8Array(await response.arrayBuffer());
}
