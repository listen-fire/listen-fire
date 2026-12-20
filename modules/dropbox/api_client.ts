import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import type { ModuleLog } from 'module-kit/define';
import { declaredRequests, retryingFetch } from 'module-kit/retry_fetch';
import type { RequestBodySource, StreamingFetch, StreamingRequestInit } from 'module-kit/request_body';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import packageJson from './package.json';
import { DEFAULT_DROPBOX_SETTINGS } from './settings';

/** An error's message with its `cause` chain unwound: undici throws
 *  `TypeError: fetch failed` and puts the reason (DNS, reset, TLS) on `cause`. */
function describeError(error: unknown): string {
  const messageOf = (value: unknown): string => (value instanceof Error ? value.message : String(value));
  let message = messageOf(error);
  const seen = new Set<unknown>([error]);
  let current: unknown = error instanceof Error ? error.cause : undefined;
  while (current !== undefined && current !== null && !seen.has(current)) {
    seen.add(current);
    const detail = messageOf(current);
    if (detail && !message.includes(detail)) message += `: ${detail}`;
    current = current instanceof Error ? current.cause : undefined;
  }
  return message;
}

export interface DropboxClientOptions {
  /** Both Dropbox hosts at once: the dev loop's fake serves RPC and content
   *  from one. */
  baseUrl?: string;
  /** The host's fetch. Default: the global one. */
  fetch?: StreamingFetch;
  /** Told of each retry. */
  log?: ModuleLog;
  /** The most pages of one folder's entries one read takes (`folder_pages`). */
  folderPages?: number;
}

/** Dropbox's most entries in one page of a folder. */
const FOLDER_PAGE_SIZE = 2000;

/** Dropbox answered a read with a status that is not a success. */
export class DropboxApiError extends Error {
  constructor(message: string, readonly status: number) {
    super(message);
    this.name = 'DropboxApiError';
  }
}

/** The text of a failed answer, for its message only. A body that cannot be read must not change the kind of the failure, which the status already decided. */
async function bodyForMessage(response: Response): Promise<string> {
  try {
    return await response.text();
  } catch {
    return '(the answer body could not be read)';
  }
}

/** What a failed answer becomes. A 401 becomes `CredentialRefusedError`: the host refreshes the credential and calls again, and a write is called again as well because Dropbox answered before it did anything. A 408 on a write means the request timed out after Dropbox may have acted, so it becomes `WriteMayHaveAppliedError`, as a lost answer does. Any other 4xx on a write is `WriteNotAppliedError`, since Dropbox refused it. Any other failed answer to a write (a 501, a 302, a 5xx) is `WriteMayHaveAppliedError`: it is not a refusal, so nothing says Dropbox did not act. */
function failedAnswer(message: string, options: { status: number; write: boolean }): Error {
  const { status, write } = options;
  if (status === 401) return new CredentialRefusedError(`${message}. Dropbox refused the access token: reconnect the @lf/dropbox credential.`);
  if (!write) return new DropboxApiError(message, status);
  if (status === 408) return new WriteMayHaveAppliedError(message, { status });
  return status >= 400 && status < 500 ? new WriteNotAppliedError(message, { status }) : new WriteMayHaveAppliedError(message, { status });
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function stringOrUndefined(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

export class DropboxClient {
  private readonly fetchImpl: StreamingFetch;
  private accessToken: string;
  /** RPC host; overridden by the test-harness redirect (fake-channels). */
  private apiBase: string;
  /** Content host (upload/download). The real API splits hosts; the fake
   *  serves both from one, so a baseUrl override applies to both. */
  private contentBase: string;
  private readonly folderPages: number;

  constructor(accessToken: string, options?: DropboxClientOptions) {
    // A read (a listing, a download) is sent again after a 429, a 5xx or a lost
    // answer; a write only after a 429, since any other failure may have applied it.
    // Dropbox takes a listing and a download as POSTs, so package.json declares them.
    this.fetchImpl = retryingFetch(options?.fetch ?? fetch, {
      declared: declaredRequests(packageJson),
      onRetry: (note) => options?.log?.warn(`[dropbox] ${note.because}; retry ${note.attempt}/${note.of} in ${note.waitMs}ms`),
    });
    this.accessToken = accessToken;
    this.apiBase = options?.baseUrl ?? 'https://api.dropboxapi.com';
    this.contentBase = options?.baseUrl ?? 'https://content.dropboxapi.com';
    this.folderPages = options?.folderPages ?? DEFAULT_DROPBOX_SETTINGS.folderPages;
  }

  /**
   * `fetch`, but a network-level throw is re-raised naming the operation —
   * so a failed filing run reads "Dropbox upload failed — getaddrinfo
   * ENOTFOUND …", not the bare "fetch failed". Non-OK HTTP responses are the
   * caller's to interpret (they carry status + body already).
   */
  private async netFetch(op: string, url: string, init: StreamingRequestInit): Promise<Response> {
    try {
      return await this.fetchImpl(url, init);
    } catch (err) {
      const message = `Dropbox ${op} failed — ${describeError(err)}`;
      // The kit says whether a write may have been applied; the prefix must not hide that.
      if (err instanceof WriteMayHaveAppliedError) throw new WriteMayHaveAppliedError(message, { cause: err, ...(err.status === undefined ? {} : { status: err.status }) });
      if (err instanceof WriteNotAppliedError) throw new WriteNotAppliedError(message, { cause: err, ...(err.status === undefined ? {} : { status: err.status }) });
      throw new Error(message);
    }
  }

  private async rpc(endpoint: string, body: Record<string, unknown>, options: { write: boolean }): Promise<unknown> {
    const response = await this.netFetch(`rpc(${endpoint})`, `${this.apiBase}/2/${endpoint}`, {
      method: 'POST',
      headers: {
        'Authorization': `Bearer ${this.accessToken}`,
        'Content-Type': 'application/json',
      },
      body: JSON.stringify(body),
    });

    if (!response.ok) {
      const text = await bodyForMessage(response);
      const message = `Dropbox API error (${endpoint}): ${response.status} ${text}`;
      throw failedAnswer(message, { status: response.status, write: options.write });
    }

    return this.answerOf(response, { what: `rpc(${endpoint})`, write: options.write });
  }

  /** The JSON of an answer Dropbox gave with a success status. For a write Dropbox has acted by then, so a body that cannot be read says nothing of how: it may have been applied, and is not sent again. */
  private async answerOf(response: Response, options: { what: string; write: boolean }): Promise<unknown> {
    try {
      return await response.json();
    } catch (error) {
      if (!options.write) throw error;
      throw new WriteMayHaveAppliedError(`Dropbox ${options.what} answered, but its answer could not be read (${describeError(error)}); the write may have been applied`, { cause: error });
    }
  }

  /** Every entry of a folder: `list_folder`, then `list_folder/continue` with the cursor while Dropbox says there is more. A folder longer than `folder_pages` fails by name; it never returns the pages it had. */
  async listFolder(
    path: string,
  ): Promise<{ name: string; path: string; isFolder: boolean; size: number | null }[]> {
    const what = path === '' ? "the account's root folder" : `the folder "${path}"`;
    const entries: unknown[] = [];
    const cursors = new Set<string>();
    let page = await this.folderPage('files/list_folder', { path: path || '', recursive: false, include_deleted: false, limit: FOLDER_PAGE_SIZE });
    for (let pages = 1; ; pages++) {
      entries.push(...page.entries);
      if (!page.hasMore) break;
      if (cursors.has(page.cursor)) {
        throw new Error(`@lf/dropbox: reading ${what} was given the same cursor twice, after ${pages} pages and ${entries.length} entries, so it cannot tell where the rest is.`);
      }
      if (pages >= this.folderPages) {
        throw new Error(`@lf/dropbox: reading ${what} stopped after ${pages} pages (${entries.length} entries) with more still to read. Raise the setting folder_pages (now ${this.folderPages}) to read more.`);
      }
      cursors.add(page.cursor);
      page = await this.folderPage('files/list_folder/continue', { cursor: page.cursor });
    }
    return entries.map((entry) => {
      if (!isRecord(entry)) throw new Error(`Dropbox listed ${what} with an entry that is not a record`);
      return {
        name: String(entry.name),
        path: String(entry.path_display),
        isFolder: entry['.tag'] === 'folder',
        size: typeof entry.size === 'number' ? entry.size : null,
      };
    });
  }

  private async folderPage(endpoint: string, body: Record<string, unknown>): Promise<{ entries: unknown[]; hasMore: boolean; cursor: string }> {
    const data = await this.rpc(endpoint, body, { write: false });
    const entries = isRecord(data) ? data.entries : undefined;
    if (!Array.isArray(entries)) throw new Error(`Dropbox ${endpoint} answered with no entries`);
    const hasMore = isRecord(data) && data.has_more === true;
    const cursor = isRecord(data) ? stringOrUndefined(data.cursor) : undefined;
    if (hasMore && cursor === undefined) throw new Error(`Dropbox ${endpoint} said there is more and gave no cursor`);
    return { entries, hasMore, cursor: cursor ?? '' };
  }

  /** A file's bytes, as the stream Dropbox answered with and the length it stated. Dropbox addresses by path; the path IS the handle. */
  async download(path: string): Promise<{ body: ReadableStream<Uint8Array>; size?: number }> {
    const response = await this.netFetch(`download(${path})`, `${this.contentBase}/2/files/download`, {
      method: 'POST',
      headers: {
        'Authorization': `Bearer ${this.accessToken}`,
        'Dropbox-API-Arg': JSON.stringify({ path }),
      },
    });
    if (!response.ok) {
      const text = await bodyForMessage(response);
      throw failedAnswer(`Dropbox download failed (${path}): ${response.status} ${text}`, { status: response.status, write: false });
    }
    if (!response.body) throw new DropboxApiError(`Dropbox download failed (${path}): the answer has no body`, response.status);
    const stated = Number(response.headers.get('content-length'));
    return { body: response.body, ...(response.headers.has('content-length') && Number.isSafeInteger(stated) && stated >= 0 ? { size: stated } : {}) };
  }

  async findFolder({ name, parentPath }: { name: string; parentPath: string }): Promise<string | null> {
    try {
      const entries = await this.listFolder(parentPath);
      const match = entries.find((e) => e.isFolder && e.name.toLowerCase() === name.toLowerCase());
      return match?.path ?? null;
    } catch (error) {
      // A parent Dropbox does not have holds no such folder, and creating one makes the parent too.
      // Any other failure is not an answer about the folder: a write must not go on past it.
      if (error instanceof DropboxApiError && error.status === 409 && error.message.includes('not_found')) return null;
      throw error;
    }
  }

  async createFolder({ name, parentPath }: { name: string; parentPath: string }): Promise<{ path: string }> {
    const fullPath = `${parentPath}/${name}`;
    const data = await this.rpc('files/create_folder_v2', { path: fullPath }, { write: true });
    const path = isRecord(data) && isRecord(data.metadata) ? stringOrUndefined(data.metadata.path_display) : undefined;
    if (path === undefined) throw new WriteMayHaveAppliedError('Dropbox rpc(files/create_folder_v2) answered with no path for the folder; the write may have been applied');
    return { path };
  }

  /** A file in one request, which Dropbox takes up to 150 MB; listen-fire's own limit for one file is lower. `body` is opened again for each send, so a retry after a 429 sends all of it from the start; `length` is declared up front, because the body is never held whole. */
  async uploadStream({ name, parentPath, body, length }: {
    name: string;
    parentPath: string;
    body: RequestBodySource;
    length: number;
  }): Promise<{ path: string }> {
    const fullPath = `${parentPath}/${name}`;
    const dropboxArg = JSON.stringify({
      path: fullPath,
      mode: { '.tag': 'overwrite' },
      autorename: true,
    });

    const response = await this.netFetch('upload', `${this.contentBase}/2/files/upload`, {
      method: 'POST',
      headers: {
        'Authorization': `Bearer ${this.accessToken}`,
        'Content-Type': 'application/octet-stream',
        'Content-Length': String(length),
        'Dropbox-API-Arg': dropboxArg,
      },
      body,
    });

    if (!response.ok) {
      const text = await bodyForMessage(response);
      throw failedAnswer(`Dropbox upload failed: ${response.status} ${text}`, { status: response.status, write: true });
    }

    const data = await this.answerOf(response, { what: 'upload', write: true });
    const path = isRecord(data) ? stringOrUndefined(data.path_display) : undefined;
    if (path === undefined) throw new WriteMayHaveAppliedError('Dropbox upload answered with no path for the file; the write may have been applied');
    return { path };
  }

  async uploadBytes({ name, parentPath, bytes }: {
    name: string;
    parentPath: string;
    bytes: Uint8Array;
  }): Promise<{ path: string }> {
    return this.uploadStream({ name, parentPath, body: bytes, length: bytes.byteLength });
  }

  async createTextFile({ name, content, parentPath }: {
    name: string;
    content: string;
    parentPath: string;
  }): Promise<{ path: string }> {
    return this.uploadBytes({ name, parentPath, bytes: new TextEncoder().encode(content) });
  }
}
