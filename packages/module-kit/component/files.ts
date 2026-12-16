// `ctx.files` over the handle a host lends a component for one call. The host
// moves a file's bytes as component-model streams; this file gives the module
// the shapes an author writes against (async iterables of chunks) and passes
// the host's text on when it refuses.

import type { FileRef } from 'engine-contracts';

import type { FileBytes, ModuleFileStreams, PutFileInput } from '../define';
import type { CallCtx } from './state';

/** The largest piece the host is sent or sends in one write. */
export const CHUNK_BYTES = 65_536;

/** The host refused a `put` or a `read`; `message` is its text, unchanged. */
export class FilesRefusedError extends Error {
  override name = 'FilesRefusedError';
}

/** `collect` met more bytes than the limit its caller named. */
export class FileTooLargeError extends Error {
  override name = 'FileTooLargeError';
}

/** A `read` ended at a count other than the file's size, so what the author
 *  got is not the whole file. The host ends a stream it cut and then fails the
 *  call, but the author's code may already have treated the bytes as whole. */
export class FileCutShortError extends Error {
  override name = 'FileCutShortError';
}

/** A stream the host lends: componentize-qjs's reading end, iterated in chunks. */
export type HostFileStream = AsyncIterable<Uint8Array> & { drop?(): void };

/** The host's `call-files` functions as a component imports them
 *  (`import * as files from 'lf:module/call-files@0.1.0'`): an `option` is
 *  the value or `undefined`, and a refusal is a thrown `Error`. */
export interface CallFilesImports {
  put(cx: CallCtx, name: string, contentType: string, size: bigint | undefined, body: AsyncIterable<Uint8Array>): Promise<string>;
  read(cx: CallCtx, file: string): Promise<HostFileStream>;
}

function isAsyncIterable(value: unknown): value is AsyncIterable<Uint8Array> {
  return typeof value === 'object' && value !== null && typeof Reflect.get(value, Symbol.asyncIterator) === 'function';
}

function isReadableStream(value: unknown): value is ReadableStream<Uint8Array> {
  return typeof value === 'object' && value !== null && typeof Reflect.get(value, 'getReader') === 'function';
}

/** Whatever an author has, as an async iterable of chunks. */
async function* chunksOf(source: FileBytes): AsyncGenerator<Uint8Array> {
  if (source instanceof Uint8Array) {
    yield source;
  } else if (isAsyncIterable(source)) {
    for await (const chunk of source) yield chunk;
  } else if (isReadableStream(source)) {
    const reader = source.getReader();
    try {
      for (;;) {
        const next = await reader.read();
        if (next.done) return;
        yield next.value;
      }
    } finally {
      await reader.cancel().catch(() => undefined);
      reader.releaseLock();
    }
  } else {
    throw new TypeError('a file source is a Uint8Array, an async iterable of Uint8Array or a ReadableStream of Uint8Array');
  }
}

/** The chunks cut to at most `CHUNK_BYTES`; empty ones are left out. */
export async function* inPieces(source: FileBytes): AsyncGenerator<Uint8Array> {
  for await (const chunk of chunksOf(source)) {
    for (let at = 0; at < chunk.length; at += CHUNK_BYTES) yield chunk.subarray(at, at + CHUNK_BYTES);
  }
}

function refused(error: unknown): Error {
  return new FilesRefusedError(error instanceof Error ? error.message : String(error));
}

/** Lets a source the host will never read go: a stream is cancelled, an iterator is returned. */
async function release(source: FileBytes): Promise<void> {
  if (source instanceof Uint8Array) return;
  if (isAsyncIterable(source)) await source[Symbol.asyncIterator]().return?.(undefined);
  else if (isReadableStream(source)) await source.cancel();
}

function declaredSize(size: number | undefined): bigint | undefined {
  if (size === undefined) return undefined;
  if (!Number.isSafeInteger(size) || size < 0) throw new TypeError(`a file's size is a whole number of bytes, not ${size}`);
  return BigInt(size);
}

function isStoredFile(value: unknown): value is FileRef {
  return typeof value === 'object' && value !== null && Reflect.get(value, '__brand') === 'FileRef';
}

export function filesOverHandle(cx: CallCtx, imports: CallFilesImports): ModuleFileStreams {
  return {
    async put(source: FileBytes, input: PutFileInput): Promise<FileRef> {
      let size: bigint | undefined;
      try {
        size = declaredSize(input.size);
      } catch (error) {
        await release(source).catch(() => undefined);
        throw error;
      }
      let sourceFailed: { error: unknown } | undefined;
      // The build tool lowers an async generator to the host's stream; a stream made by hand traps here.
      const body = (async function* () {
        try {
          yield* inPieces(source);
        } catch (error) {
          sourceFailed = { error };
          throw error;
        }
      })();
      let answer: string;
      try {
        answer = await imports.put(cx, input.name, input.contentType, size, body);
      } catch (error) {
        // The host may stop reading before the source ends: the author's `finally` and a stream's reader are released here.
        await body.return(undefined).catch(() => undefined);
        throw sourceFailed !== undefined ? sourceFailed.error : refused(error);
      }
      const stored: unknown = JSON.parse(answer);
      if (!isStoredFile(stored)) throw new Error('the host answered a file value that is not a file');
      return stored;
    },
    // A read can fail partway: when the stream ends at a count other than the file's size, the iterator throws `FileCutShortError`.
    read(file: FileRef): AsyncIterable<Uint8Array> {
      return (async function* () {
        let stream: HostFileStream;
        try {
          stream = await imports.read(cx, JSON.stringify(file));
        } catch (error) {
          throw refused(error);
        }
        const chunks = stream[Symbol.asyncIterator]();
        let finished = false;
        let got = 0;
        try {
          for (;;) {
            const next = await chunks.next();
            if (next.done) {
              finished = true;
              if (file.size !== undefined && got !== file.size) {
                throw new FileCutShortError(`the file "${file.name ?? ''}" ended after ${got} of ${file.size} bytes`);
              }
              return;
            }
            got += next.value.length;
            yield next.value;
          }
        } finally {
          // A call may hold only eight streams open: one left unread would count against it.
          if (!finished) {
            await chunks.return?.();
            stream.drop?.();
          }
        }
      })();
    },
  };
}

/**
 * `source` gathered into one `Uint8Array`. Past `limit` bytes it throws a
 * `FileTooLargeError` before it holds the chunk that crossed the line, and
 * stops reading `source`.
 */
export async function collect(source: FileBytes, input: { limit: number }): Promise<Uint8Array> {
  const { limit } = input;
  if (!Number.isSafeInteger(limit) || limit < 0) throw new TypeError(`collect needs a limit in bytes (a whole number, 0 or more), not ${limit}`);
  const held: Uint8Array[] = [];
  let total = 0;
  for await (const chunk of chunksOf(source)) {
    total += chunk.length;
    if (total > limit) throw new FileTooLargeError(`the file is larger than the limit of ${limit} bytes`);
    held.push(chunk);
  }
  const whole = new Uint8Array(total);
  let at = 0;
  for (const chunk of held) {
    whole.set(chunk, at);
    at += chunk.length;
  }
  return whole;
}
