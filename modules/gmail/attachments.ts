// Attachments: an attachment's bytes are read from Gmail into the host's file
// store when a program reads the attachment's file. A file attached to a send
// still refuses by name until the send moves bytes too.

import type { ResolvedFileSource } from 'module-kit/define';
import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { GmailApiError, GmailAttachmentTooLargeError, type GmailApiClient } from './api_client';
import type { GmailSettings } from './settings';
import { decodeAttachmentId } from './types';

export const GMAIL_ATTACHMENTS_UNSUPPORTED =
  'The Gmail component does not attach a file to a message yet. Give the file as inline Content, or leave it out.';

/** The send path's reader of a file it was handed: nothing was sent when this refuses. */
export async function refuseAttachedFile(): Promise<never> {
  throw new WriteNotAppliedError(GMAIL_ATTACHMENTS_UNSUPPORTED);
}

/**
 * The bytes behind an attachment's file value. Gmail answers them as text
 * inside a JSON answer, so they are held whole once (and a text of them once
 * more while decoded), bounded by the setting `max_attachment_bytes`. The
 * attachment's own listed size is checked first, so one past the limit costs
 * no request.
 */
export async function readAttachment(
  input: { handle: string; name: string | undefined; size: number | undefined; contentType: string | undefined },
  access: { client: GmailApiClient; settings: GmailSettings },
): Promise<ResolvedFileSource> {
  const key = decodeAttachmentId(input.handle);
  if (key === undefined) {
    throw new Error(`Gmail: the file's handle "${input.handle}" is not one this module issued (a message id and an attachment id), so nothing was requested.`);
  }
  const named = `attachment ${input.name === undefined ? key.attachmentId : `"${input.name}"`} of message ${key.messageId}`;
  const limit = access.settings.maxAttachmentBytes;
  const tooLarge = (bytes: number): Error =>
    new Error(`Gmail: ${named} is ${bytes} bytes, past the ${limit} bytes this module reads for one attachment (the setting max_attachment_bytes), so it was not stored.`);
  if (input.size !== undefined && input.size > limit) throw tooLarge(input.size);
  let bytes: Uint8Array;
  try {
    bytes = await access.client.getAttachment({ ...key, maxBytes: limit });
  } catch (error) {
    if (error instanceof GmailAttachmentTooLargeError) throw tooLarge(error.bytes);
    if (error instanceof GmailApiError && error.status === 404) {
      throw new Error(`Gmail: ${named} is not in the mailbox any more (Gmail answered 404): the message or the attachment was deleted, so there is no file to store.`);
    }
    throw error;
  }
  return { source: bytes, size: bytes.length, ...(input.contentType !== undefined ? { contentType: input.contentType } : {}) };
}
