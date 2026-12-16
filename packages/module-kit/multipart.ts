// A `multipart/form-data` body from small fields and file parts whose length is
// known, with the exact `Content-Length`: a vendor needs the length before the
// first byte, and the host counts the bytes a call sends against it.

import { inPieces } from './component/files';
import type { FileBytes } from './define';

/** A file part: a source with its name, type and exact length in bytes. A function opens a fresh source for each send. */
export interface MultipartFile {
  /** The form field's name. */
  name: string;
  filename: string;
  contentType: string;
  /** Exact: the form's length is computed from it, and a source that ends elsewhere fails the send. */
  length: number;
  source: FileBytes | (() => FileBytes);
}

export interface MultipartInput {
  fields?: Record<string, string> | Array<[string, string]>;
  files: MultipartFile[];
  /** Only for a test that needs a known boundary; a form picks its own. */
  boundary?: string;
}

export interface MultipartForm {
  contentType: string;
  contentLength: number;
  /** `contentType` and `contentLength` as the headers they go in. */
  headers: { 'content-type': string; 'content-length': string };
  /** A function when every part can be opened again, else the one source. */
  body: FileBytes | (() => FileBytes);
}

/** A part's own bytes ended at another count than the length it was declared with. */
export class MultipartLengthError extends Error {
  override name = 'MultipartLengthError';
}

// The standard's escapes for a name or a file name in a header line.
function escaped(text: string): string {
  return text.replace(/\r/g, '%0D').replace(/\n/g, '%0A').replace(/"/g, '%22');
}

function crlfValue(text: string): string {
  return text.replace(/\r\n|\r|\n/g, '\r\n');
}

function randomBoundary(): string {
  const bytes = new Uint8Array(18);
  crypto.getRandomValues(bytes);
  return `lf-${Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')}`;
}

function lineFree(text: string, what: string): void {
  if (/[\r\n]/.test(text)) throw new TypeError(`a multipart ${what} cannot hold a line break: "${text.replace(/\r/g, '\\r').replace(/\n/g, '\\n')}"`);
}

function pickBoundary(requested: string | undefined, texts: string[]): string {
  if (requested !== undefined) {
    if (texts.some((text) => text.includes(requested))) throw new TypeError('the boundary occurs in a field of the form');
    return requested;
  }
  for (let attempt = 0; attempt < 8; attempt++) {
    const candidate = randomBoundary();
    if (!texts.some((text) => text.includes(candidate))) return candidate;
  }
  throw new Error('no boundary was found that is absent from the fields of the form');
}

export function multipartForm(input: MultipartInput): MultipartForm {
  const encoder = new TextEncoder();
  const fields = Array.isArray(input.fields) ? input.fields : Object.entries(input.fields ?? {});
  for (const file of input.files) {
    if (!Number.isSafeInteger(file.length) || file.length < 0) {
      throw new TypeError(`the multipart part "${file.name}" needs its length in bytes (a whole number, 0 or more): a vendor needs the form's length before the first byte`);
    }
    lineFree(file.contentType, 'part content type');
  }
  const boundary = pickBoundary(input.boundary, [
    ...fields.flatMap(([name, value]) => [name, value]),
    ...input.files.flatMap((file) => [file.name, file.filename, file.contentType]),
  ]);

  const small = fields.map(([name, value]) => encoder.encode(`--${boundary}\r\nContent-Disposition: form-data; name="${escaped(name)}"\r\n\r\n${crlfValue(value)}\r\n`));
  const heads = input.files.map((file) =>
    encoder.encode(`--${boundary}\r\nContent-Disposition: form-data; name="${escaped(file.name)}"; filename="${escaped(file.filename)}"\r\nContent-Type: ${file.contentType}\r\n\r\n`),
  );
  const ending = encoder.encode(`--${boundary}--\r\n`);
  const tail = encoder.encode('\r\n');

  const contentLength =
    small.reduce((total, part) => total + part.length, 0) +
    heads.reduce((total, head) => total + head.length, 0) +
    input.files.reduce((total, file) => total + file.length + tail.length, 0) +
    ending.length;
  const contentType = `multipart/form-data; boundary=${boundary}`;

  async function* open(): AsyncGenerator<Uint8Array> {
    for (const part of small) yield part;
    for (const [at, file] of input.files.entries()) {
      yield heads[at];
      let sent = 0;
      const source = typeof file.source === 'function' ? file.source() : file.source;
      for await (const piece of inPieces(source)) {
        sent += piece.length;
        if (sent > file.length) throw new MultipartLengthError(`the multipart part "${file.name}" held more than the ${file.length} bytes it was declared with`);
        yield piece;
      }
      if (sent !== file.length) throw new MultipartLengthError(`the multipart part "${file.name}" ended after ${sent} of the ${file.length} bytes it was declared with`);
      yield tail;
    }
    yield ending;
  }

  const again = input.files.every((file) => typeof file.source === 'function' || file.source instanceof Uint8Array);
  return {
    contentType,
    contentLength,
    headers: { 'content-type': contentType, 'content-length': String(contentLength) },
    body: again ? open : open(),
  };
}
