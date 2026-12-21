// The Drive v3 client: plain fetch over the host's fetch, through the kit's
// retries (google_fetch.ts), with a token the caller supplies per call. It
// holds only that token, never a refresh token: whoever hands it the token
// keeps it fresh (the module's host, or the platform's own client for the
// platform's callers). Every id and name goes into a path or a query encoded.

import type { FileBytes } from 'module-kit/define';
import type { RequestBodySource, StreamingFetch } from 'module-kit/request_body';
import type { RetryFetchOptions } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { DRIVE_FOLDER_PAGES_DEFAULT, DRIVE_FOLDER_PAGE_SIZE_DEFAULT, DRIVE_UPLOAD_SENDS_DEFAULT } from '../settings';
import { CredentialRefusedError } from 'module-kit/adapter_protocol';

import { GoogleApiError, googleFetch, googleSaid, multipartRelated, queryString } from '../google_fetch';
import { WriteCall, turnedAway, writing, type WriteNaming } from '../write_call';

/** One Drive item as the read surface projects it. */
export interface DriveItem {
  id: string;
  name: string;
  mimeType: string;
  webViewLink: string | null;
  size: number | null;
  /** In Google's trash. Only a read of one item asks for it. */
  trashed?: boolean;
}

export const DRIVE_FOLDER_MIME = 'application/vnd.google-apps.folder';
const DRIVE_DOC_MIME = 'application/vnd.google-apps.document';
const DRIVE_ROOT = 'https://www.googleapis.com';
const ITEM_FIELDS = 'id,name,mimeType,webViewLink,size';

export interface GoogleDriveClientOptions {
  /** The current access token, asked for per call. */
  accessToken: () => Promise<string>;
  /** The host's fetch; a component's also sends a streamed body (an upload). */
  fetch: StreamingFetch;
  /** The test harness redirect (the dev loop's fake): Google's root URL. */
  baseUrl?: string;
  /** The kit's retry options, for a test to collapse the waits. */
  retry?: RetryFetchOptions;
  /** The most pages of one folder's children a read takes (`settings.ts`). */
  folderPages?: number;
  /** The children one page of a folder asks for (`folder_page_size`). */
  folderPageSize?: number;
  /** The most PUTs one upload sends its session (`upload_sends`). */
  uploadSends?: number;
}

/** A text inside a quoted term of a Drive query (`name = '…'`): Drive reads
 *  a backslash and a single quote escaped by a backslash. */
export function driveQueryText(value: string): string {
  return value.replace(/\\/g, '\\\\').replace(/'/g, "\\'");
}

/** Drive's answer for a file, as far as this client reads it. */
interface DriveFileAnswer {
  id?: string | null;
  name?: string | null;
  mimeType?: string | null;
  webViewLink?: string | null;
  size?: string | number | null;
  trashed?: boolean | null;
}

function toDriveItem(f: DriveFileAnswer): DriveItem {
  return {
    id: f.id ?? '',
    name: f.name ?? '',
    mimeType: f.mimeType ?? '',
    webViewLink: f.webViewLink ?? null,
    size: f.size != null ? Number(f.size) : null,
    ...(f.trashed != null ? { trashed: f.trashed } : {}),
  };
}

/** Whether a failed upload `PUT` may have reached Google: the kit says so of
 *  a write cut off or answered with a server error, and Google of any status
 *  that does not turn the request away: a 308 is the session holding part of
 *  the file, a 408 a clock that ran out while the bytes were arriving. */
function mayHaveReachedGoogle(err: unknown): boolean {
  if (err instanceof GoogleApiError) return !turnedAway(err.status);
  return err instanceof WriteMayHaveAppliedError;
}

/** A name as a failure's text shows it: each control character as `?`, so a
 *  name cannot start a line of its own in a log or a run's output. */
export function shown(name: string): string {
  return name.replace(/[\x00-\x1f\x7f]/g, '?');
}

/** Whether a text holds a character no header may carry. */
export function holdsControlCharacter(text: string): boolean {
  return /[\x00-\x1f\x7f]/.test(text);
}

interface MadeFile {
  id: string;
  webViewLink: string;
  /** The length Google holds, when its answer states it. */
  size?: number;
}

/** The made file in Google's answer, if it names an id. */
function fileOf(answer: unknown): MadeFile | undefined {
  if (typeof answer !== 'object' || answer === null) return undefined;
  const id: unknown = Reflect.get(answer, 'id');
  const link: unknown = Reflect.get(answer, 'webViewLink');
  const size = Number(Reflect.get(answer, 'size') ?? Number.NaN);
  if (typeof id !== 'string' || id === '') return undefined;
  return { id, webViewLink: typeof link === 'string' ? link : '', ...(Number.isSafeInteger(size) && size >= 0 ? { size } : {}) };
}

/** The write a request of this client is part of, named: the one handed in, or one of its own. */
function callFor(call: WriteCall | undefined, naming: Omit<WriteNaming, 'look'>): WriteCall {
  const write = call ?? new WriteCall();
  write.named({ ...naming, look: 'Look in the folder before running again.' });
  return write;
}

function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** The body from byte `offset` on, opened again for each send. */
function startingAt(body: RequestBodySource, offset: number): () => FileBytes {
  return () => skipped(typeof body === 'function' ? body() : body, offset);
}

async function* skipped(bytes: FileBytes, offset: number): AsyncGenerator<Uint8Array> {
  if (bytes instanceof Uint8Array) {
    yield bytes.subarray(offset);
    return;
  }
  let left = offset;
  for await (const chunk of chunksOf(bytes)) {
    if (left >= chunk.byteLength) {
      left -= chunk.byteLength;
      continue;
    }
    yield left === 0 ? chunk : chunk.subarray(left);
    left = 0;
  }
}

async function* chunksOf(bytes: AsyncIterable<Uint8Array> | ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  if (Symbol.asyncIterator in bytes) {
    for await (const chunk of bytes) yield chunk;
    return;
  }
  const reader = bytes.getReader();
  try {
    for (let read = await reader.read(); !read.done; read = await reader.read()) yield read.value;
  } finally {
    reader.releaseLock();
  }
}

export class GoogleDriveClient {
  private readonly root: string;
  private readonly send: StreamingFetch;
  /** For a request that makes no file however often it is sent: only an
   *  upload's open request and its status question. */
  private readonly ask: StreamingFetch;

  constructor(private readonly options: GoogleDriveClientOptions) {
    this.root = (options.baseUrl ?? DRIVE_ROOT).replace(/\/+$/, '');
    this.send = googleFetch(options.fetch, options.retry);
    this.ask = googleFetch(options.fetch, { ...options.retry, mayRetry: () => true });
  }

  /** One request to Drive; an answer that is not a success throws, naming
   *  what was asked and what Drive said. */
  private async request(input: {
    what: string;
    method: 'GET' | 'POST' | 'PUT';
    /** A path under Google's root, or a whole URL Google answered with. */
    path: string | URL;
    query?: Record<string, string | number | undefined>;
    headers?: Record<string, string>;
    json?: unknown;
    body?: { contentType: string; bytes: Uint8Array };
    /** A body sent with the length it declares, opened again for each send. */
    stream?: { contentType: string; length: number; source: RequestBodySource };
    /** The failure's words, from Google's own; else what was asked and what Google said. */
    failed?: (said: string) => string;
    /** Sent again after any passing failure: only for a request that makes no
     *  file however often it is sent (an upload's open request). */
    repeatable?: true;
    /** The write this request is part of: told what its answer showed. */
    call?: WriteCall;
  }): Promise<Response> {
    const headers: Record<string, string> = { Authorization: `Bearer ${await this.options.accessToken()}` };
    let body: RequestBodySource | string | undefined;
    if (input.json !== undefined) {
      headers['Content-Type'] = 'application/json';
      body = JSON.stringify(input.json);
    } else if (input.body !== undefined) {
      headers['Content-Type'] = input.body.contentType;
      body = input.body.bytes;
    } else if (input.stream !== undefined) {
      headers['Content-Type'] = input.stream.contentType;
      headers['Content-Length'] = String(input.stream.length);
      body = input.stream.source;
    }
    Object.assign(headers, input.headers);
    const url = input.path instanceof URL ? input.path.href : `${this.root}${input.path}${queryString(input.query ?? {})}`;
    const send = input.repeatable === true ? this.ask : input.call === undefined ? this.send : input.call.watching(this.send);
    const response = await send(url, {
      method: input.method,
      headers,
      ...(body !== undefined ? { body } : {}),
    });
    if (!response.ok) {
      const text = await response.text().catch(() => '');
      const said = googleSaid(response.status, text);
      const message = input.failed !== undefined ? input.failed(said) : `Google Drive: ${input.what} failed: HTTP ${response.status}: ${text.slice(0, 300)}`;
      throw new GoogleApiError(message, response.status, { said });
    }
    return response;
  }

  private async json<T>(input: Parameters<GoogleDriveClient['request']>[0]): Promise<T> {
    return (await (await this.request(input)).json()) as T;
  }

  /** `files.create` with the metadata and the media in one
   *  `multipart/related` body, as Google's upload endpoint takes it. */
  private async createWithMedia(input: {
    what: string;
    metadata: Record<string, unknown>;
    media: { contentType: string; body: Uint8Array | string };
    call: WriteCall;
  }): Promise<{ id: string; webViewLink: string }> {
    const answer = await this.json<DriveFileAnswer>({
      what: input.what,
      method: 'POST',
      path: '/upload/drive/v3/files',
      query: { fields: 'id,webViewLink', uploadType: 'multipart' },
      body: multipartRelated([
        { contentType: 'application/json', body: JSON.stringify(input.metadata) },
        input.media,
      ]),
      call: input.call,
    });
    if (!answer.id) throw new Error('Google answered no id for the Doc');
    return { id: answer.id, webViewLink: answer.webViewLink ?? '' };
  }

  async findFolder(options: { name: string; parentId: string }): Promise<string | null> {
    const q = [
      `name = '${driveQueryText(options.name)}'`,
      `'${driveQueryText(options.parentId)}' in parents`,
      `mimeType = '${DRIVE_FOLDER_MIME}'`,
      'trashed = false',
    ].join(' and ');
    const answer = await this.json<{ files?: DriveFileAnswer[] }>({
      what: 'finding a folder',
      method: 'GET',
      path: '/drive/v3/files',
      query: { q, fields: 'files(id,name)', spaces: 'drive' },
    });
    return answer.files?.[0]?.id ?? null;
  }

  async createFolder(options: { name: string; parentId: string; call?: WriteCall }): Promise<{ id: string; webViewLink: string }> {
    const call = callFor(options.call, { subject: `Google Drive: creating the folder '${shown(options.name)}'`, change: 'made the folder' });
    return writing(call, async () => {
      const answer = await this.json<DriveFileAnswer>({
        what: 'creating a folder',
        method: 'POST',
        path: '/drive/v3/files',
        query: { fields: 'id,webViewLink' },
        json: { name: options.name, mimeType: DRIVE_FOLDER_MIME, parents: [options.parentId] },
        call,
      });
      if (!answer.id) throw new Error('Google answered no folder id');
      return { id: answer.id, webViewLink: answer.webViewLink ?? '' };
    });
  }

  /** Text imported as a Google Doc (or the type given). */
  async createDocument(options: {
    name: string;
    content: string;
    parentId: string;
    mimeType?: string;
    call?: WriteCall;
  }): Promise<{ id: string; webViewLink: string }> {
    const call = callFor(options.call, { subject: `Google Drive: creating the Doc '${shown(options.name)}'`, change: 'made the Doc' });
    return writing(call, () =>
      this.createWithMedia({
        what: 'creating a document',
        metadata: { name: options.name, mimeType: options.mimeType ?? DRIVE_DOC_MIME, parents: [options.parentId] },
        media: { contentType: 'text/plain', body: options.content },
        call,
      }),
    );
  }

  /** A file's bytes, uploaded as they are, in Google's resumable upload: one
   *  request opens the session with the metadata, and one `PUT` sends the
   *  whole file to it with its length. Google documents its single request
   *  (`multipart`) upload for 5 MB or less, and the resumable one for larger
   *  files; a file the host holds may be up to 100 MiB. The metadata names no
   *  type, so Drive takes the one the upload states. `body` is opened again
   *  for each send. */
  async uploadFile(options: {
    name: string;
    parentId: string;
    body: RequestBodySource;
    length: number;
    mimeType?: string;
    /** The write this upload is part of; else the upload is a write of its own. */
    call?: WriteCall;
  }): Promise<{ id: string; webViewLink: string }> {
    const named = `uploading '${shown(options.name)}'`;
    const call = callFor(options.call, { subject: `Google Drive: ${named}`, change: 'made the file' });
    return writing(call, () => this.upload({ ...options, named, call }));
  }

  private async upload(options: {
    name: string;
    parentId: string;
    body: RequestBodySource;
    length: number;
    mimeType?: string;
    named: string;
    call: WriteCall;
  }): Promise<{ id: string; webViewLink: string }> {
    const { length, named, call } = options;
    const contentType = options.mimeType ?? 'application/octet-stream';
    const failed = (said: string) => `Google Drive: ${named} failed: Google answered ${said}`;
    let opened: Response;
    try {
      opened = await this.request({
        what: named,
        method: 'POST',
        path: '/upload/drive/v3/files',
        query: { fields: 'id,webViewLink,size', uploadType: 'resumable' },
        headers: { 'Content-Type': 'application/json; charset=UTF-8', 'X-Upload-Content-Type': contentType, 'X-Upload-Content-Length': String(length) },
        json: { name: options.name, parents: [options.parentId] },
        failed,
        repeatable: true,
      });
    } catch (err) {
      // Opening a session makes no file, so a failure here changed nothing
      // that a run would make twice. A token Google refused is the host's to
      // handle, and a refusal already says it was not applied.
      if (err instanceof GoogleApiError || err instanceof CredentialRefusedError) throw err;
      throw new WriteNotAppliedError(`Google Drive: ${named} failed: no upload session was opened (${messageOf(err)}). Nothing was sent.`, { cause: err });
    }
    const session = this.uploadSession({ named, location: opened.headers.get('location') });
    const made = await this.sendToSession({ session, named, contentType, length, body: options.body, failed, call });
    if (made.size !== undefined && made.size !== length) {
      call.exists(`the file ${made.id}`);
      throw call.mayHaveApplied(`Google holds ${made.size} bytes of it, not the ${length} sent`);
    }
    return { id: made.id, webViewLink: made.webViewLink };
  }

  /** Sends the file to its session until Google holds it all. */
  private async sendToSession(options: {
    session: URL;
    named: string;
    contentType: string;
    length: number;
    body: RequestBodySource;
    failed: (said: string) => string;
    call: WriteCall;
  }): Promise<MadeFile> {
    const { session, named, contentType, length, failed, call } = options;
    // Each round sends what Google does not hold yet. After a send that may
    // have reached Google, the session is asked what it holds, never a second
    // session opened: a second one would make a second file. A round that
    // moves Google no further ends the upload, and so does the last send the
    // setting allows: a Google that takes a byte a round would otherwise be
    // sent a large file a byte at a time.
    let from = 0;
    let lastHeld = -1;
    for (let sends = 1; ; sends++) {
      const round = await this.sendRound({
        session,
        named,
        stream: { contentType, length: length - from, source: from === 0 ? options.body : startingAt(options.body, from) },
        ...(lastHeld < 0 ? {} : { range: `bytes ${from}-${length - 1}/${length}` }),
        failed,
        call,
      });
      if ('file' in round) return round.file;
      const state = await this.uploadState({ session, length, call, ...round });
      if ('file' in state) return state.file;
      if (state.held <= lastHeld || state.held >= length) {
        throw call.mayHaveApplied(`${round.happened}, and Google holds ${state.held} of its ${length} bytes without finishing it`, round.cause);
      }
      if (sends >= (this.options.uploadSends ?? DRIVE_UPLOAD_SENDS_DEFAULT)) {
        throw call.mayHaveApplied(`${round.happened}, and Google holds ${state.held} of its ${length} bytes after ${sends} sends`, round.cause);
      }
      lastHeld = state.held;
      from = state.held;
    }
  }

  /** The upload session Google named. The token goes with every request to
   *  it, so a session anywhere but the root Google was reached at is refused,
   *  and so is one with no address: nothing is sent, and no file is made. */
  private uploadSession(input: { named: string; location: string | null }): URL {
    const refused = (why: string) => new WriteNotAppliedError(`Google Drive: ${input.named} failed: Google ${why}. Nothing was sent.`);
    if (input.location === null || input.location === '') throw refused('opened no upload session (its answer named no Location)');
    let session: URL;
    try {
      session = new URL(input.location, `${this.root}/`);
    } catch {
      throw refused('named its upload session at an address that cannot be read');
    }
    const root = new URL(this.root);
    if (session.origin !== root.origin) throw refused(`named its upload session on ${session.host}, not ${root.host}`);
    return session;
  }

  /** One `PUT` of the file (or its rest) to the session: the file Google made,
   *  or what happened when Google may have taken it without saying so. Any
   *  other failure is thrown as it is. */
  private async sendRound(input: {
    session: URL;
    named: string;
    stream: { contentType: string; length: number; source: RequestBodySource };
    range?: string;
    failed: (said: string) => string;
    call: WriteCall;
  }): Promise<{ file: MadeFile } | { happened: string; cause?: unknown }> {
    let sent: Response;
    try {
      sent = await this.request({
        what: input.named,
        method: 'PUT',
        path: input.session,
        stream: input.stream,
        ...(input.range === undefined ? {} : { headers: { 'Content-Range': input.range } }),
        failed: input.failed,
        call: input.call,
      });
    } catch (err) {
      if (!mayHaveReachedGoogle(err)) throw err;
      return { happened: `the upload was interrupted (${messageOf(err)})`, cause: err };
    }
    const answer = await sent.json().then(
      (parsed: unknown) => fileOf(parsed) ?? 'it named no file id',
      (err: unknown) => `it is not JSON: ${messageOf(err)}`,
    );
    if (typeof answer === 'string') return { happened: `Google accepted the upload, but its answer could not be read (${answer})` };
    return { file: answer };
  }

  /** What an upload session holds, asked as Google's resumable upload
   *  documents it: an empty `PUT` with `Content-Range: bytes *\/<total>`.
   *  Google answers the finished file (200 or 201), or 308 with the bytes it
   *  holds in `Range` (none when it has no `Range`). Asking changes nothing,
   *  so the question is sent again after any passing failure. When the state
   *  cannot be learned, the upload may have made the file. */
  private async uploadState(input: { session: URL; length: number; call: WriteCall; happened: string; cause?: unknown }): Promise<{ file: MadeFile } | { held: number }> {
    const { happened } = input;
    const unknown = (why: string, cause?: unknown): WriteMayHaveAppliedError =>
      input.call.mayHaveApplied(`${happened}, and Google could not be asked whether it finished (${why})`, cause ?? input.cause);
    let answer: Response;
    try {
      answer = await this.ask(input.session.href, {
        method: 'PUT',
        headers: { Authorization: `Bearer ${await this.options.accessToken()}`, 'Content-Range': `bytes */${input.length}`, 'Content-Length': '0' },
        body: new Uint8Array(0),
      });
    } catch (err) {
      throw unknown(messageOf(err), err);
    }
    if (answer.status === 200 || answer.status === 201) {
      const file = fileOf(await answer.json().catch(() => undefined));
      if (file === undefined) throw unknown('Google says the upload finished, but its answer named no file');
      return { file };
    }
    if (answer.status === 308) {
      const range = answer.headers.get('range');
      if (range === null) return { held: 0 };
      const last = /^bytes=0-(\d+)$/.exec(range.trim())?.[1];
      if (last === undefined) throw unknown(`Google answered a range it holds that cannot be read: ${range.slice(0, 100)}`);
      return { held: Number(last) + 1 };
    }
    const text = await answer.text().catch(() => '');
    if (answer.status === 404 || answer.status === 410) throw unknown(`the upload session is gone: Google answered ${googleSaid(answer.status, text)}`);
    throw unknown(`Google answered ${googleSaid(answer.status, text)}`);
  }

  /** `files.copy`: a copy of a file the app may read, placed in `parentId`.
   *  Under drive.file the copy is created by the app, so it is granted. */
  async copyFile(options: { fileId: string; name?: string; parentId: string; call?: WriteCall }): Promise<DriveItem> {
    const call = callFor(options.call, { subject: `Google Drive: copying ${options.fileId}`, change: 'made the copy' });
    return writing(call, async () => {
      const answer = await this.json<DriveFileAnswer>({
        what: `copying ${options.fileId}`,
        method: 'POST',
        path: `/drive/v3/files/${encodeURIComponent(options.fileId)}/copy`,
        query: { fields: ITEM_FIELDS },
        json: { ...(options.name !== undefined ? { name: options.name } : {}), parents: [options.parentId] },
        call,
      });
      if (!answer.id) throw new Error('Google answered no id for the copy');
      return toDriveItem(answer);
    });
  }

  // ── Read surface ──────────────────────────────────────────────────────────

  /** The children of a folder ('root' = My Drive), folders and files alike,
   *  read to the end: each page's `nextPageToken` is followed, up to the
   *  setting's bound on pages. Past the bound, or on a page token Google gives
   *  twice, the read fails: a short list is never answered. A `limit` is the
   *  caller's own cap and takes the one page it asks for. */
  async listChildren(options: {
    parentId: string;
    /** Restrict to folders only / non-folders only; absent = everything. */
    kind?: 'folder' | 'file';
    limit?: number;
  }): Promise<DriveItem[]> {
    const q = [
      `'${driveQueryText(options.parentId)}' in parents`,
      'trashed = false',
      ...(options.kind === 'folder' ? [`mimeType = '${DRIVE_FOLDER_MIME}'`] : []),
      ...(options.kind === 'file' ? [`mimeType != '${DRIVE_FOLDER_MIME}'`] : []),
    ].join(' and ');
    const maxPages = options.limit === undefined ? (this.options.folderPages ?? DRIVE_FOLDER_PAGES_DEFAULT) : 1;
    const pageSize = options.limit ?? this.options.folderPageSize ?? DRIVE_FOLDER_PAGE_SIZE_DEFAULT;
    const items: DriveItem[] = [];
    const seenTokens = new Set<string>();
    let pageToken: string | undefined;
    for (let page = 1; ; page++) {
      const answer = await this.json<{ files?: DriveFileAnswer[]; nextPageToken?: string }>({
        what: 'listing a folder',
        method: 'GET',
        path: '/drive/v3/files',
        query: { q, fields: `nextPageToken,files(${ITEM_FIELDS})`, pageSize, spaces: 'drive', pageToken },
      });
      items.push(...(answer.files ?? []).flatMap((f) => (f.id ? [toDriveItem(f)] : [])));
      const next = answer.nextPageToken;
      if (next === undefined || next === '' || options.limit !== undefined) return items;
      if (seenTokens.has(next)) {
        throw new Error(`Google Drive: the folder ${options.parentId}: Google gave the page token "${next}" twice, so its list was not read.`);
      }
      seenTokens.add(next);
      if (page >= maxPages) {
        throw new Error(
          `Google Drive: the folder ${options.parentId} has more than ${maxPages} pages of children (${pageSize} each), so its list was not read. ` +
            'Raise the connection\'s folder_pages setting, or read a smaller folder.',
        );
      }
      pageToken = next;
    }
  }

  /** A file's fields, or null when Drive does not have it (or this
   *  connection was not granted it: Drive answers 404 for both). */
  async getFile(options: { fileId: string }): Promise<DriveItem | null> {
    try {
      const answer = await this.json<DriveFileAnswer>({
        what: `reading ${options.fileId}`,
        method: 'GET',
        path: `/drive/v3/files/${encodeURIComponent(options.fileId)}`,
        query: { fields: `${ITEM_FIELDS},trashed` },
      });
      return answer.id ? toDriveItem(answer) : null;
    } catch (err) {
      if (err instanceof GoogleApiError && err.status === 404) return null;
      throw err;
    }
  }

  /** The file's length as Drive records it, if it records one (a file with
   *  bytes does; a Google native file does not). */
  async fileSize(options: { fileId: string }): Promise<number | undefined> {
    const answer = await this.json<DriveFileAnswer>({
      what: `reading the size of ${options.fileId}`,
      method: 'GET',
      path: `/drive/v3/files/${encodeURIComponent(options.fileId)}`,
      query: { fields: 'size' },
      failed: (said) => `Google answered ${said}`,
    });
    const size = answer.size == null ? undefined : Number(answer.size);
    return size !== undefined && Number.isSafeInteger(size) && size >= 0 ? size : undefined;
  }

  /** The file's bytes, as they arrive, and the length Google states. Only a
   *  file with binary content has them: a Google native file is exported,
   *  which this client does not do. A refusal is Google's own words. */
  async downloadFile(options: { fileId: string }): Promise<{ body: ReadableStream<Uint8Array>; size?: number }> {
    const response = await this.request({
      what: `downloading ${options.fileId}`,
      method: 'GET',
      path: `/drive/v3/files/${encodeURIComponent(options.fileId)}`,
      query: { alt: 'media' },
      failed: (said) => `Google answered ${said}`,
    });
    if (response.body === null) throw new Error('Google Drive: the download answered no body');
    const stated = Number(response.headers.get('content-length'));
    return { body: response.body, ...(response.headers.has('content-length') && Number.isSafeInteger(stated) && stated >= 0 ? { size: stated } : {}) };
  }
}
