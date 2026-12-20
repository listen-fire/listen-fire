// Attachments: an attachment's bytes are read from Gmail into the host's file
// store when a program reads the attachment's file, and the bytes of a stored
// file are read into the message when a program attaches it to a send.

import { DOCUMENT_STORE_OWNER, type FileRef } from 'engine-contracts';
import { collect } from 'module-kit/component/files';
import type { ModuleContext, ModuleFileStreams, ResolvedFileSource } from 'module-kit/define';
import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { GmailApiError, GmailAttachmentTooLargeError, GmailAttachmentUnreadableError, type GmailApiClient } from './api_client';
import type { GmailSettings } from './settings';
import { decodeAttachmentId } from './types';

/** A file reaches a send as bytes the host holds, or as a web address only. This module reaches only Gmail, so the second cannot be read. */
export function stored(ref: FileRef): boolean {
  return ref.source !== undefined && 'ownerAdapterType' in ref.source && ref.source.ownerAdapterType === DOCUMENT_STORE_OWNER;
}

/** The bytes of a file handed to a send, read through the host's file store, at most `limit` of them: a file past it throws `FileTooLargeError` having kept nothing. */
export async function readStoredFile(ctx: Pick<ModuleContext<ModuleFileStreams>, 'files'>, ref: FileRef, input: { limit: number }): Promise<Uint8Array> {
  if (!stored(ref)) {
    throw new WriteNotAppliedError(
      `Gmail: the file${ref.name !== undefined ? ` "${ref.name}"` : ''} is held as ${typeof ref.url === 'string' ? 'a web address' : 'a file of another system'}, not in the file store, and this module reaches only Gmail, so it cannot read it. Nothing was sent.`,
    );
  }
  return collect(ctx.files.read(ref), input);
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
    bytes = await access.client.getAttachment({ ...key, maxBytes: limit, ...(input.size !== undefined ? { listedSize: input.size } : {}) });
  } catch (error) {
    if (error instanceof GmailAttachmentTooLargeError) throw tooLarge(error.bytes);
    if (error instanceof GmailAttachmentUnreadableError) throw new Error(`Gmail: ${named} could not be stored: ${error.reason}.`);
    if (error instanceof GmailApiError && error.status === 404) {
      throw new Error(`Gmail: ${named} is not in the mailbox any more (Gmail answered 404): the message or the attachment was deleted, so there is no file to store.`);
    }
    throw error;
  }
  return { source: bytes, size: bytes.length, ...(input.contentType !== undefined ? { contentType: input.contentType } : {}) };
}
