// The Meta WhatsApp Cloud API, as the adapter writes through it: a reply (text,
// media, interactive), a reaction, the typing indicator. One client per
// sending number: Meta addresses a send to `/{phone_number_id}/messages`, so
// which number a reply leaves from is which client sends it.
//
// The platform's own sends as itself (verification codes, templates, its
// legacy pipeline's replies) build on this client too (lf-platform's apps/api
// services/whatsapp/metaApi.ts).

import type { ModuleLog } from 'module-kit/define';
import { declaredRequests, retryingFetch } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { NO_FILE_BYTES_IN_A_COMPONENT } from './file_bytes';
import packageJson from './package.json';

export const META_GRAPH_BASE_URL = 'https://graph.facebook.com/v19.0';

/** The credentials one Meta WhatsApp number sends with. */
export interface WhatsappNumberCreds {
  accessToken: string;
  phoneNumberId: string;
}

/**
 * A phone number as Meta takes a recipient: no `whatsapp:` transport prefix,
 * a leading `+`, digits only after it.
 */
export function formatWhatsappRecipient(phoneNumber: string): string {
  let formatted = phoneNumber.replace(/^whatsapp:/, '');
  if (!formatted.startsWith('+')) formatted = `+${formatted}`;
  return formatted.replace(/[^\d+]/g, '');
}

function described(error: unknown): Record<string, unknown> {
  return { error: error instanceof Error ? error.message : String(error) };
}

/**
 * The fetch every Meta and Twilio call goes through. A read (describing or
 * fetching a media item) is sent again after a 429, a 5xx or a lost answer. A
 * send is a POST that Meta may have acted on, so it is sent again only after a
 * 429 or a connection that was never made; any other failure ends it as "may
 * have been applied".
 */
export function retryingMetaFetch(fetchImpl: typeof fetch, log?: ModuleLog): typeof fetch {
  return retryingFetch(fetchImpl, {
    declared: declaredRequests(packageJson),
    ...(log === undefined ? {} : { onRetry: (note) => log.warn(`[whatsapp] ${note.because}; retry ${note.attempt}/${note.of} in ${note.waitMs}ms`) }),
  });
}

/** What the kit said about a send, under the client's own name for the call; any other error is not the kit's to tell. */
function withOutcomeKept(what: string, error: unknown): WriteMayHaveAppliedError | WriteNotAppliedError | undefined {
  if (error instanceof WriteMayHaveAppliedError) return new WriteMayHaveAppliedError(`${what} — ${error.message}`, { cause: error, ...(error.status === undefined ? {} : { status: error.status }) });
  if (error instanceof WriteNotAppliedError) return new WriteNotAppliedError(`${what} — ${error.message}`, { cause: error, ...(error.status === undefined ? {} : { status: error.status }) });
  return undefined;
}

/** A 408 means Meta timed out the request after it may have acted. */
function requireNotTimedOut(response: Response, what: string): void {
  if (response.status === 408) {
    throw new WriteMayHaveAppliedError(`${what}: HTTP 408 (the request timed out); the write may have been applied, so it was not sent again`, { status: 408 });
  }
}

/** A 401 is Meta refusing the access token before it did anything, so nothing was sent; the text names the credential to reconnect. */
function requireSignedIn(response: Response, what: string): void {
  if (response.status === 401) {
    throw new WriteNotAppliedError(`${what}: HTTP 401, Meta refused the access token: reconnect the @lf/whatsapp credential`, { status: 401 });
  }
}

/** A failed answer that is not a 4xx (a 501, a redirect) is no refusal: nothing says Meta did not act, so the send is not sent again. A 5xx the kit sends again never gets here as a response. */
function requireRefusal(response: Response, what: string): void {
  if (!response.ok && (response.status < 400 || response.status >= 500)) {
    throw new WriteMayHaveAppliedError(`${what}: HTTP ${response.status}; the write may have been applied, so it was not sent again`, { status: response.status });
  }
}

/** Meta answered a send with success and no message id: it may have sent it. */
function sentIdOrThrow(answer: unknown, what: string): string {
  const id = sentMessageId(answer);
  if (id === null) throw new WriteMayHaveAppliedError(`${what}: Meta answered without a message id; the write may have been applied`);
  return id;
}

/** The file part of a media upload and the form fields beside it. The body is built by the Node entry (`node_stream.ts`): a component has no `FormData`. */
export interface MediaUpload {
  fields: Record<string, string>;
  file: { bytes: Uint8Array; filename: string; mimeType: string };
}

export type UploadBody = (upload: MediaUpload) => BodyInit;

/** Meta's media category for a MIME type; anything else is a document. */
function mediaKind(mimeType: string): 'image' | 'video' | 'audio' | 'document' {
  if (mimeType.startsWith('image/')) return 'image';
  if (mimeType.startsWith('video/')) return 'video';
  if (mimeType.startsWith('audio/')) return 'audio';
  return 'document';
}

export interface WhatsappClientOptions {
  graphBaseUrl: string;
  fetch: typeof fetch;
  log: ModuleLog;
  uploadBody?: UploadBody;
}

export class WhatsappCloudClient {
  private readonly messagesUrl: string;

  constructor(
    private readonly creds: WhatsappNumberCreds,
    private readonly options: WhatsappClientOptions,
  ) {
    this.messagesUrl = `${options.graphBaseUrl}/${creds.phoneNumberId}/messages`;
  }

  /** The Meta phone number id this client sends from. */
  get numberId(): string {
    return this.creds.phoneNumberId;
  }

  private post(body: unknown): Promise<Response> {
    return this.options.fetch(this.messagesUrl, {
      method: 'POST',
      headers: { Authorization: `Bearer ${this.creds.accessToken}`, 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
  }

  /** Mark the message read and show the typing indicator. Meta clears it when
   *  a reply sends, or after about 25 seconds; there is no off. */
  async sendTypingOn(waMessageId: string): Promise<boolean> {
    try {
      const response = await this.post({
        messaging_product: 'whatsapp',
        message_id: waMessageId,
        status: 'read',
        typing_indicator: { type: 'text' },
      });
      requireNotTimedOut(response, 'Meta typing indicator');
      requireSignedIn(response, 'Meta typing indicator');
      requireRefusal(response, 'Meta typing indicator');
      if (!response.ok) {
        const errorData: unknown = await response.json().catch(() => ({}));
        this.options.log.error('Meta WhatsApp API Error:', { error: errorData });
        throw new Error(`HTTP ${response.status}: ${response.statusText}`);
      }
      return true;
    } catch (error: unknown) {
      this.options.log.error('Failed to send typing on via Meta WhatsApp API:', described(error));
      const outcome = withOutcomeKept('Failed to send typing on', error);
      if (outcome !== undefined) throw outcome;
      return false;
    }
  }

  async sendReaction(to: string, waMessageId: string, emoji: string): Promise<boolean> {
    try {
      const response = await this.post({
        messaging_product: 'whatsapp',
        to: formatWhatsappRecipient(to),
        type: 'reaction',
        reaction: { message_id: waMessageId, emoji },
      });
      requireNotTimedOut(response, 'Meta reaction');
      requireSignedIn(response, 'Meta reaction');
      requireRefusal(response, 'Meta reaction');
      if (!response.ok) {
        const errorData: unknown = await response.json().catch(() => ({}));
        this.options.log.error('Meta WhatsApp API reaction error:', { error: errorData });
        return false;
      }
      return true;
    } catch (error: unknown) {
      this.options.log.error('Failed to send reaction via Meta WhatsApp API:', described(error));
      const outcome = withOutcomeKept('Failed to send reaction', error);
      if (outcome !== undefined) throw outcome;
      return false;
    }
  }

  /** A text message; the sent message's id. Throws when Meta refuses it. */
  async sendTextMessage(to: string, message: string, options: { replyToMessageId?: string } = {}): Promise<string | null> {
    try {
      const response = await this.post({
        messaging_product: 'whatsapp',
        to: formatWhatsappRecipient(to),
        type: 'text',
        text: { preview_url: true, body: message },
        // Threads the send as a reply — WhatsApp renders it quoting the
        // referenced message.
        ...(options.replyToMessageId !== undefined ? { context: { message_id: options.replyToMessageId } } : {}),
      });
      requireNotTimedOut(response, 'Meta message send');
      requireSignedIn(response, 'Meta message send');
      requireRefusal(response, 'Meta message send');
      if (!response.ok) {
        const errorData: unknown = await response.json().catch(() => ({}));
        this.options.log.error('Meta WhatsApp API Error:', { status: response.status, statusText: response.statusText, error: errorData });
        throw new Error(`HTTP ${response.status}: ${response.statusText}`);
      }
      const messageId = sentIdOrThrow(await response.json().catch(() => undefined), 'Meta message send');
      this.options.log.info('Message sent successfully via Meta WhatsApp API:', { messageId, to: formatWhatsappRecipient(to) });
      return messageId;
    } catch (error: unknown) {
      this.options.log.error('Failed to send message via Meta WhatsApp API:', described(error));
      throw withOutcomeKept('Failed to send message', error) ?? new Error('Failed to send message');
    }
  }

  /**
   * An interactive message with a caller-supplied `interactive` object, passed
   * through VERBATIM (as Telegram's `reply_markup` is): a malformed object
   * surfaces as Meta's refusal at send time, never a save-time check.
   */
  async sendInteractive(to: string, interactive: unknown, options: { replyToMessageId?: string } = {}): Promise<string | null> {
    try {
      const response = await this.post({
        messaging_product: 'whatsapp',
        to: formatWhatsappRecipient(to),
        type: 'interactive',
        interactive,
        ...(options.replyToMessageId !== undefined ? { context: { message_id: options.replyToMessageId } } : {}),
      });
      requireNotTimedOut(response, 'Meta interactive send');
      requireSignedIn(response, 'Meta interactive send');
      requireRefusal(response, 'Meta interactive send');
      if (!response.ok) {
        const errorData: unknown = await response.json().catch(() => ({}));
        this.options.log.error('Meta WhatsApp API interactive-send error:', { error: errorData });
        return null;
      }
      return sentIdOrThrow(await response.json().catch(() => undefined), 'Meta interactive send');
    } catch (error: unknown) {
      this.options.log.error('Failed to send interactive message via Meta WhatsApp API:', described(error));
      const outcome = withOutcomeKept('Failed to send interactive message', error);
      if (outcome !== undefined) throw outcome;
      return null;
    }
  }

  /**
   * A media message (image / audio / video / document by MIME): the bytes are
   * uploaded, then sent by media id. The sent message's id, or null when Meta
   * refuses (outside the 24-hour service window, say).
   */
  async sendMediaMessage(
    to: string,
    media: { buffer: Uint8Array; filename: string; mimeType: string },
    options: { caption?: string; replyToMessageId?: string } = {},
  ): Promise<string | null> {
    // Outside the try: a client that cannot build an upload is not Meta refusing the message.
    if (this.options.uploadBody === undefined) throw new Error(NO_FILE_BYTES_IN_A_COMPONENT);
    try {
      const mediaId = await this.uploadMedia(media.buffer, media.filename, media.mimeType);
      const kind = mediaKind(media.mimeType);
      const response = await this.post({
        messaging_product: 'whatsapp',
        to: formatWhatsappRecipient(to),
        type: kind,
        [kind]: {
          id: mediaId,
          // Audio doesn't take captions; documents carry a filename.
          ...(options.caption !== undefined && kind !== 'audio' ? { caption: options.caption } : {}),
          ...(kind === 'document' ? { filename: media.filename } : {}),
        },
        ...(options.replyToMessageId !== undefined ? { context: { message_id: options.replyToMessageId } } : {}),
      });
      requireNotTimedOut(response, 'Meta media send');
      requireSignedIn(response, 'Meta media send');
      requireRefusal(response, 'Meta media send');
      if (!response.ok) {
        const errorData: unknown = await response.json().catch(() => ({}));
        this.options.log.error('Meta WhatsApp API media-send error:', { error: errorData });
        return null;
      }
      return sentIdOrThrow(await response.json().catch(() => undefined), 'Meta media send');
    } catch (error: unknown) {
      this.options.log.error('Failed to send media message via Meta WhatsApp API:', described(error));
      const outcome = withOutcomeKept('Failed to send media message', error);
      if (outcome !== undefined) throw outcome;
      return null;
    }
  }

  /** Upload bytes to the number's media store; Meta's id for them. */
  async uploadMedia(buffer: Uint8Array, filename: string, mimeType: string): Promise<string> {
    const uploadUrl = `${this.options.graphBaseUrl}/${this.creds.phoneNumberId}/media`;
    // A document is uploaded under its own MIME type, the rest under their
    // category.
    const kind = mediaKind(mimeType);
    const { uploadBody } = this.options;
    if (uploadBody === undefined) throw new Error(NO_FILE_BYTES_IN_A_COMPONENT);
    const body = uploadBody({
      fields: { messaging_product: 'whatsapp', type: kind === 'document' ? mimeType : kind },
      file: { bytes: buffer, filename, mimeType },
    });
    this.options.log.info('Uploading media:', { filename, mimeType, uploadUrl, bufferSize: buffer.length });
    let answer: unknown;
    try {
      const response = await this.options.fetch(uploadUrl, {
        method: 'POST',
        headers: { Authorization: `Bearer ${this.creds.accessToken}` },
        body,
      });
      requireNotTimedOut(response, 'Meta media upload');
      requireSignedIn(response, 'Meta media upload');
      answer = await response.json().catch(() => ({}));
      if (response.status !== 200) {
        this.options.log.error('WhatsApp API upload error response:', { status: response.status, statusText: response.statusText, data: answer });
        throw new Error(`WhatsApp API Error: ${uploadErrorMessage(answer) ?? `HTTP ${response.status}: ${response.statusText}`}`);
      }
    } catch (error: unknown) {
      this.options.log.error('WhatsApp API upload error:', described(error));
      throw withOutcomeKept('Failed to upload media to WhatsApp', error) ?? new Error('Failed to upload media to WhatsApp');
    }
    const id = isRecord(answer) && typeof answer.id === 'string' && answer.id !== '' ? answer.id : null;
    if (id === null) {
      this.options.log.error('Invalid media upload response:', { data: answer });
      throw new Error('Failed to upload media to WhatsApp');
    }
    this.options.log.info('Media uploaded successfully:', { mediaId: id, filename, mimeType, bufferSize: buffer.length });
    return id;
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** `messages[0].id` of Meta's answer to a send. */
function sentMessageId(answer: unknown): string | null {
  if (!isRecord(answer) || !Array.isArray(answer.messages)) return null;
  const first: unknown = answer.messages[0];
  return isRecord(first) && typeof first.id === 'string' && first.id !== '' ? first.id : null;
}

function uploadErrorMessage(answer: unknown): string | undefined {
  if (!isRecord(answer)) return undefined;
  const error = answer.error;
  if (isRecord(error) && typeof error.message === 'string' && error.message !== '') return error.message;
  return typeof answer.message === 'string' && answer.message !== '' ? answer.message : undefined;
}

/** The deployment's numbers: the primary, and the movements number when one is
 *  configured. The movements number lives in the same Meta app as the
 *  primary, so it sends with the primary's token. */
export interface WhatsappNumbersConfig {
  accessToken: string;
  phoneNumberId: string;
  movementsPhoneNumberId?: string;
  graphBaseUrl: string;
  fetch: typeof fetch;
  log: ModuleLog;
  /** Builds the multipart body of a media upload; absent where nothing can (a component). */
  uploadBody?: UploadBody;
}

/**
 * The send client for a Meta `phone_number_id`, so a reply goes out FROM the
 * number its message arrived on: the primary when the id is absent (an old
 * position, the Twilio path) or one no configured number has (logged; a
 * client is never made up for an unconfigured number).
 */
export function whatsappNumbers(config: WhatsappNumbersConfig): (phoneNumberId?: string) => WhatsappCloudClient {
  const options = {
    graphBaseUrl: config.graphBaseUrl,
    fetch: retryingMetaFetch(config.fetch, config.log),
    log: config.log,
    ...(config.uploadBody === undefined ? {} : { uploadBody: config.uploadBody }),
  };
  const primary = new WhatsappCloudClient({ accessToken: config.accessToken, phoneNumberId: config.phoneNumberId }, options);
  const byId = new Map<string, WhatsappCloudClient>([[primary.numberId, primary]]);
  const movementsId = config.movementsPhoneNumberId?.trim();
  const movementsToken = config.accessToken.trim();
  if (movementsId && movementsToken) {
    byId.set(movementsId, new WhatsappCloudClient({ accessToken: movementsToken, phoneNumberId: movementsId }, options));
  }
  return (phoneNumberId) => {
    if (!phoneNumberId) return primary;
    const found = byId.get(phoneNumberId);
    if (found) return found;
    config.log.warn('[whatsapp] no configured number for phone_number_id — using primary', { phoneNumberId });
    return primary;
  };
}

/**
 * A media item Meta delivered by id, downloaded with the token of the app it
 * was delivered to: the id names a short-lived URL (Graph `/{media-id}`),
 * which is fetched with the same token. The answer is the bytes' response.
 */
export async function downloadMetaMedia(
  config: { graphBaseUrl: string; accessToken: string; fetch: typeof fetch; log?: ModuleLog },
  mediaId: string,
): Promise<Response> {
  const auth = { Authorization: `Bearer ${config.accessToken}` };
  const fetchImpl = retryingMetaFetch(config.fetch, config.log);
  let described: Response;
  try {
    described = await fetchImpl(`${config.graphBaseUrl}/${encodeURIComponent(mediaId)}`, { headers: auth });
  } catch (error: unknown) {
    throw new Error(`whatsapp: Meta media ${mediaId} could not be described — ${error instanceof Error ? error.message : String(error)}`, { cause: error });
  }
  if (!described.ok) throw new Error(`whatsapp: Meta media ${mediaId} could not be described (status ${described.status}).`);
  const { url } = (await described.json()) as { url?: unknown };
  if (typeof url !== 'string' || url === '') throw new Error(`whatsapp: Meta media ${mediaId} has no download URL.`);
  try {
    return await fetchImpl(url, { headers: auth });
  } catch (error: unknown) {
    throw new Error(`whatsapp: Meta media ${mediaId} could not be fetched — ${withoutLink(error instanceof Error ? error.message : String(error), url)}`, { cause: error });
  }
}

/** The link Meta handed out is signed in its query: the text keeps where it points, not the signature. */
function withoutLink(text: string, link: string): string {
  if (!URL.canParse(link)) return text.split(link).join('the media link');
  const { origin, pathname, search } = new URL(link);
  const kept = text.split(link).join(`${origin}${pathname}`);
  return search.length > 1 ? kept.split(search).join('') : kept;
}
