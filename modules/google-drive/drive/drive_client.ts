// The Drive v3 client: plain fetch over the host's fetch, through the kit's
// retries (google_fetch.ts), with a token the caller supplies per call. It
// holds only that token, never a refresh token: whoever hands it the token
// keeps it fresh (the module's host, or the platform's own client for the
// platform's callers). Every id and name goes into a path or a query encoded.

import type { RequestBodySource, StreamingFetch } from 'module-kit/request_body';
import type { RetryFetchOptions } from 'module-kit/retry_fetch';

import { DRIVE_FOLDER_PAGES_DEFAULT, DRIVE_FOLDER_PAGE_SIZE_DEFAULT } from '../settings';
import { GoogleApiError, googleFetch, googleSaid, multipartRelated, queryString } from '../google_fetch';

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

export class GoogleDriveClient {
  private readonly root: string;
  private readonly send: StreamingFetch;

  constructor(private readonly options: GoogleDriveClientOptions) {
    this.root = (options.baseUrl ?? DRIVE_ROOT).replace(/\/+$/, '');
    this.send = googleFetch(options.fetch, options.retry);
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
    const response = await this.send(url, {
      method: input.method,
      headers,
      ...(body !== undefined ? { body } : {}),
    });
    if (!response.ok) {
      const text = await response.text().catch(() => '');
      const message = input.failed !== undefined ? input.failed(googleSaid(response.status, text)) : `Google Drive: ${input.what} failed: HTTP ${response.status}: ${text.slice(0, 300)}`;
      throw new GoogleApiError(message, response.status);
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
    });
    if (!answer.id) throw new Error(`Google Drive: ${input.what} answered no id`);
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

  async createFolder(options: { name: string; parentId: string }): Promise<{ id: string; webViewLink: string }> {
    const answer = await this.json<DriveFileAnswer>({
      what: 'creating a folder',
      method: 'POST',
      path: '/drive/v3/files',
      query: { fields: 'id,webViewLink' },
      json: { name: options.name, mimeType: DRIVE_FOLDER_MIME, parents: [options.parentId] },
    });
    if (!answer.id) throw new Error('Google Drive: failed to create folder');
    return { id: answer.id, webViewLink: answer.webViewLink ?? '' };
  }

  /** Text imported as a Google Doc (or the type given). */
  async createDocument(options: {
    name: string;
    content: string;
    parentId: string;
    mimeType?: string;
  }): Promise<{ id: string; webViewLink: string }> {
    return this.createWithMedia({
      what: 'creating a document',
      metadata: { name: options.name, mimeType: options.mimeType ?? DRIVE_DOC_MIME, parents: [options.parentId] },
      media: { contentType: 'text/plain', body: options.content },
    });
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
  }): Promise<{ id: string; webViewLink: string }> {
    const contentType = options.mimeType ?? 'application/octet-stream';
    const failed = (said: string) => `Google Drive: uploading '${options.name}' failed: Google answered ${said}`;
    const opened = await this.request({
      what: `uploading '${options.name}'`,
      method: 'POST',
      path: '/upload/drive/v3/files',
      query: { fields: 'id,webViewLink', uploadType: 'resumable' },
      headers: { 'Content-Type': 'application/json; charset=UTF-8', 'X-Upload-Content-Type': contentType, 'X-Upload-Content-Length': String(options.length) },
      json: { name: options.name, parents: [options.parentId] },
      failed,
    });
    const location = opened.headers.get('location');
    if (location === null || location === '') {
      throw new Error(`Google Drive: uploading '${options.name}' failed: Google opened no upload session (its answer named no Location). Nothing was sent.`);
    }
    const sent = await this.request({
      what: `uploading '${options.name}'`,
      method: 'PUT',
      path: new URL(location, `${this.root}/`),
      stream: { contentType, length: options.length, source: options.body },
      failed,
    });
    const answer = (await sent.json()) as DriveFileAnswer;
    if (!answer.id) throw new Error(`Google Drive: uploading '${options.name}' answered no id`);
    return { id: answer.id, webViewLink: answer.webViewLink ?? '' };
  }

  /** `files.copy`: a copy of a file the app may read, placed in `parentId`.
   *  Under drive.file the copy is created by the app, so it is granted. */
  async copyFile(options: { fileId: string; name?: string; parentId: string }): Promise<DriveItem> {
    const answer = await this.json<DriveFileAnswer>({
      what: `copying ${options.fileId}`,
      method: 'POST',
      path: `/drive/v3/files/${encodeURIComponent(options.fileId)}/copy`,
      query: { fields: ITEM_FIELDS },
      json: { ...(options.name !== undefined ? { name: options.name } : {}), parents: [options.parentId] },
    });
    if (!answer.id) throw new Error('Google Drive: failed to copy file');
    return toDriveItem(answer);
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
