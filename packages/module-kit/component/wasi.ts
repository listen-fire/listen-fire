// The imports `globals.ts` calls, the host's `log` and WASI 0.3, as
// componentize-qjs hands them to a component: an `option` is the value or
// `undefined`, a function returning a top-level `result` returns the ok value
// or throws an error whose `payload` is the error variant, and an async import
// returns a promise that may carry `cancel()`. Only what `globals.ts` uses is
// declared; `../wit/deps/` has the whole interfaces.
//
// A `.ts` file, not a `.d.ts`, so that the kit's declaration build writes it
// beside the declarations that reference it: a referenced `.d.ts` keeps its
// source path, which is outside the published folder.

declare module 'wasi:http/types@0.3.0' {
  /** A component-model `future`'s reading end (componentize-qjs's `wit.Future`). */
  export interface FutureReader<T> {
    read(): Promise<T>;
    drop(): void;
  }
  /** A component-model `stream<u8>`'s reading end, in chunks. */
  export type ByteStreamReader = AsyncIterable<Uint8Array> & { drop(): void };

  export type Method =
    | { tag: 'get' }
    | { tag: 'head' }
    | { tag: 'post' }
    | { tag: 'put' }
    | { tag: 'delete' }
    | { tag: 'connect' }
    | { tag: 'options' }
    | { tag: 'trace' }
    | { tag: 'patch' }
    | { tag: 'other'; val: string };
  export type Scheme = { tag: 'HTTP' } | { tag: 'HTTPS' } | { tag: 'other'; val: string };
  /** `error-code`: every case is a tag; `internal-error` carries the host's message;
   *  `HTTP-request-denied` is a refusal by policy. */
  export type ErrorCode = { tag: 'internal-error'; val?: string } | { tag: 'HTTP-request-denied' } | { tag: string; val?: unknown };
  export type Outcome = { tag: 'ok'; val?: undefined } | { tag: 'err'; val: ErrorCode };
  export type TrailersOutcome = { tag: 'ok'; val?: Fields } | { tag: 'err'; val: ErrorCode };

  export class Fields {
    static fromList(entries: Array<[string, Uint8Array]>): Fields;
    copyAll(): Array<[string, Uint8Array]>;
  }

  export class Request {
    static new(
      headers: Fields,
      // An async generator is lowered to the request's own stream: the build tool traps on a stream made any other way in a world whose handle has stream functions.
      contents: ByteStreamReader | AsyncIterable<Uint8Array> | undefined,
      trailers: FutureReader<TrailersOutcome>,
      options: undefined,
    ): [Request, FutureReader<Outcome>];
    setMethod(method: Method): void;
    setScheme(scheme: Scheme | undefined): void;
    setAuthority(authority: string | undefined): void;
    setPathWithQuery(pathWithQuery: string | undefined): void;
  }

  export class Response {
    static consumeBody(response: Response, processed: FutureReader<Outcome>): [ByteStreamReader, FutureReader<TrailersOutcome>];
    getStatusCode(): number;
    getHeaders(): Fields;
  }
}

declare module 'wasi:http/client@0.3.0' {
  import type { Request, Response } from 'wasi:http/types@0.3.0';
  export function send(request: Request): Promise<Response>;
}

declare module 'wasi:clocks/monotonic-clock@0.3.0' {
  /** Nanoseconds. */
  export function waitFor(howLong: bigint): Promise<void> & { cancel?(): void };
}

declare module 'wasi:random/random@0.3.0' {
  /** Up to `maxLen` bytes from the host's random source; the host may answer fewer. */
  export function getRandomBytes(maxLen: bigint): Uint8Array;
}

declare module 'lf:module/host@0.1.0' {
  export function log(level: 'debug' | 'info' | 'warn' | 'error', message: string): void;
  export function baseUrlOverride(): string | undefined;
}

declare module 'lf:module/host-models@0.1.0' {
  /** One `HostModelRequest` as JSON; the answer as JSON, without a cost (`HostDoorModelAnswer`). Throws the host's refusal or failure as text. */
  export function call(request: string): Promise<string>;
}

declare module 'lf:module/call-files@0.1.0' {
  /** A component-model `stream<u8>`'s reading end, in chunks (componentize-qjs's own). */
  export type FileStream = AsyncIterable<Uint8Array> & { drop?(): void };
  /** Stores `body` and answers the stored file's value as JSON; throws the host's refusal as an `Error`. */
  export function put(cx: object, name: string, contentType: string, size: bigint | undefined, body: AsyncIterable<Uint8Array>): Promise<string>;
  /** `file` is a file value as JSON. Throws the host's refusal as an `Error`. */
  export function read(cx: object, file: string): Promise<FileStream>;
}

// Only the component that tests a host's refusal of both kinds of entry imports it by name.
declare module 'lf:module/call-scope@0.1.0' {
  export class CallCtx {}
}
