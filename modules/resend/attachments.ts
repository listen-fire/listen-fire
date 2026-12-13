// A stored attachment's bytes. Resend's handles are a pair of ids, because
// the URL it hands out dies after an hour, shorter than the life of a stored
// trigger event. The URL is minted when the bytes are wanted, with the
// credential's key, and the download itself takes no auth. A handle that is
// not such a pair was not issued by Resend, and is refused by name, never
// fetched.
//
// The bytes reach the host as a Node stream, which is why this module is
// served by Node today.

import { Readable } from 'node:stream';

import type { ReadableStream as WebReadableStream } from 'node:stream/web';
import type { ResolveFileRefResult } from 'movement-engine/public/adapter';

import { describeError } from 'movement-engine/public/errors';
import { FileOutsideTeamError } from 'movement-engine/public/files';

import { mintAttachmentDownloadUrl, parseResendAttachmentHandle } from './api';
import { resendApiKey, type ResendAccess } from './credential';

/** `url`'s body as a Node `Readable`, the shape `resolveFileRef` returns.
 *  Throws on a non-2xx: a failed fetch is a failed redemption. */
async function fetchToStream(access: ResendAccess, url: string): Promise<ResolveFileRefResult> {
  let res: Response;
  try {
    res = await access.fetch(url);
  } catch (err) {
    throw new Error(`resend: fetch of the attachment at "${url}" failed — ${describeError(err)}`);
  }
  if (!res.ok || !res.body) {
    throw new Error(`resend: fetch of the attachment at "${url}" failed (status ${res.status}).`);
  }
  const lengthHeader = res.headers.get('content-length');
  const size = lengthHeader ? Number(lengthHeader) : undefined;
  return {
    stream: Readable.fromWeb(res.body as unknown as WebReadableStream),
    contentType: res.headers.get('content-type') ?? undefined,
    size: size != null && Number.isFinite(size) ? size : undefined,
  };
}

/** The bytes behind a stored attachment handle. */
export async function fetchResendAttachment(handle: string, access: ResendAccess): Promise<ResolveFileRefResult> {
  const ref = parseResendAttachmentHandle(handle);
  if (ref === null) throw new FileOutsideTeamError('handle', 'resend');
  const apiKey = resendApiKey(access, 'an attachment’s download address is minted with it');
  return fetchToStream(access, await mintAttachmentDownloadUrl({ apiKey, baseUrl: access.baseUrl, fetch: access.fetch }, ref));
}
