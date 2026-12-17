// Attachments are not moved by the Gmail component yet: its host does not lend
// it a file store. Both directions refuse by name, in the same words; the
// text of a file given inline (`Content`) is sent as it always was.

import { WriteNotAppliedError } from 'module-kit/write_outcome';

export const GMAIL_ATTACHMENTS_UNSUPPORTED =
  'The Gmail component does not support attachments yet: it cannot read an attachment out of a message, and it cannot attach a file to a message. Give the file as inline Content, or leave it out.';

/** The send path's reader of a file it was handed: nothing was sent when this refuses. */
export async function refuseAttachedFile(): Promise<never> {
  throw new WriteNotAppliedError(GMAIL_ATTACHMENTS_UNSUPPORTED);
}
