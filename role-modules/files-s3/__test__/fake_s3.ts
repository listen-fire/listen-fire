// A fake S3 on this machine for the files module's tests (the unit tests here
// and the tool tests of apps/cli, which start it on a loopback port). It serves
// path style addresses (`/<bucket>/<key>`) for PUT, GET, HEAD and DELETE, and
// CHECKS every request's AWS Signature Version 4 against a made up secret with
// its own code (node:crypto, not the module's), so a wrong signature fails the
// request the way a real store fails it. It keeps every request it saw.

import { createHash, createHmac } from 'node:crypto';
import http from 'node:http';

/** Made up for the tests; they belong to no AWS account. */
export const TEST_ACCESS_KEY_ID = 'AKIATESTFAKEFAKE0001';
export const TEST_SECRET_ACCESS_KEY = 'fake/SecretKey+ForTests/0123456789abcdefghij';
export const TEST_REGION = 'eu-west-1';
export const TEST_BUCKET = 'lf-test-bucket';

export interface Seen {
  method: string;
  /** The path as it came, percent encoded. */
  path: string;
  headers: http.IncomingHttpHeaders;
  body: Buffer;
  /** Whether the signature matched the made up secret. */
  signed: boolean;
}

export interface FakeS3 {
  url: string;
  seen: Seen[];
  /** The objects held, by key (the part of the path after the bucket, decoded). */
  objects: Map<string, { body: Buffer; contentType: string | undefined }>;
  /** The next PUT is stored and its connection is cut before any answer. */
  dropNextPutAnswer(): void;
  /** Every PUT from now on is stored and its connection is cut before any answer. */
  dropEveryPutAnswer(): void;
  /** The next request, whatever it is, is answered with this status and body (nothing is stored or read). */
  failNext(status: number, body: string): void;
  /** Every request is left unanswered until the fake is closed: no limit is a race against a clock. */
  holdAnswers(): void;
  /** A GET's headers are sent at once and its body is left unsent until the fake is closed. */
  holdBodies(): void;
  close(): Promise<void>;
}

function hex(data: string | Buffer): string {
  return createHash('sha256').update(data).digest('hex');
}

function hmac(key: Buffer | string, data: string): Buffer {
  return createHmac('sha256', key).update(data).digest();
}

/** Whether `request`'s Authorization header holds the signature the made up secret gives its method, path, signed headers and payload hash. */
function signatureHolds(request: http.IncomingMessage, path: string, body: Buffer): boolean {
  const header = request.headers.authorization ?? '';
  const parts = /^AWS4-HMAC-SHA256 Credential=([^/]+)\/(\d{8})\/([^/]+)\/s3\/aws4_request, SignedHeaders=([^,]+), Signature=([0-9a-f]{64})$/.exec(header);
  if (parts === null) return false;
  const [, accessKeyId, day, region, signedHeaders, signature] = parts;
  if (accessKeyId !== TEST_ACCESS_KEY_ID || region !== TEST_REGION) return false;
  const amzDate = String(request.headers['x-amz-date'] ?? '');
  if (!amzDate.startsWith(day)) return false;
  const payloadHash = String(request.headers['x-amz-content-sha256'] ?? '');
  if (payloadHash !== hex(body)) return false;
  const [rawPath, query = ''] = path.split('?');
  const canonicalHeaders = signedHeaders
    .split(';')
    .map((name) => `${name}:${String(request.headers[name] ?? '').trim().replace(/\s+/g, ' ')}\n`)
    .join('');
  const canonical = [request.method, rawPath, query, canonicalHeaders, signedHeaders, payloadHash].join('\n');
  const toSign = ['AWS4-HMAC-SHA256', amzDate, `${day}/${region}/s3/aws4_request`, hex(canonical)].join('\n');
  const key = hmac(hmac(hmac(hmac(`AWS4${TEST_SECRET_ACCESS_KEY}`, day), region), 's3'), 'aws4_request');
  return hmac(key, toSign).toString('hex') === signature;
}

const XML = (code: string, message: string) => `<?xml version="1.0" encoding="UTF-8"?><Error><Code>${code}</Code><Message>${message}</Message></Error>`;

export async function fakeS3(): Promise<FakeS3> {
  const seen: Seen[] = [];
  const objects = new Map<string, { body: Buffer; contentType: string | undefined }>();
  let dropPut = false;
  let dropAllPuts = false;
  let failing: { status: number; body: string } | undefined;
  let release: () => void = () => undefined;
  const closing = new Promise<void>((resolve) => void (release = resolve));
  let holdingAnswers = false;
  let holdingBodies = false;
  const server = http.createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => {
      void (async () => {
        const body = Buffer.concat(chunks);
        const path = request.url ?? '/';
        const signed = signatureHolds(request, path, body);
        seen.push({ method: request.method ?? '', path, headers: request.headers, body, signed });
        if (holdingAnswers) await closing;
        const answer = (status: number, text: string, headers: Record<string, string> = {}) => {
          response.writeHead(status, { 'content-type': 'application/xml', ...headers });
          response.end(request.method === 'HEAD' ? undefined : text);
        };
        if (failing !== undefined) {
          const { status, body: text } = failing;
          failing = undefined;
          return answer(status, text);
        }
        if (!signed) return answer(403, XML('SignatureDoesNotMatch', 'The request signature we calculated does not match the signature you provided.'));
        const [rawPath] = path.split('?');
        const prefix = `/${TEST_BUCKET}/`;
        if (!rawPath.startsWith(prefix)) return answer(404, XML('NoSuchBucket', 'The specified bucket does not exist'));
        const key = rawPath
          .slice(prefix.length)
          .split('/')
          .map((part) => decodeURIComponent(part))
          .join('/');
        switch (request.method) {
          case 'PUT':
            objects.set(key, { body, contentType: request.headers['content-type'] });
            if (dropPut || dropAllPuts) {
              dropPut = false;
              return request.socket.destroy();
            }
            return answer(200, '', { etag: `"${hex(body).slice(0, 32)}"` });
          case 'GET':
          case 'HEAD': {
            const held = objects.get(key);
            if (held === undefined) return answer(404, XML('NoSuchKey', 'The specified key does not exist.'));
            response.writeHead(200, { 'content-type': held.contentType ?? 'application/octet-stream', 'content-length': String(held.body.length) });
            if (request.method === 'GET' && holdingBodies) {
              response.flushHeaders();
              await closing;
            }
            return response.end(request.method === 'HEAD' ? undefined : held.body);
          }
          case 'DELETE':
            objects.delete(key);
            return answer(204, '');
          default:
            return answer(405, XML('MethodNotAllowed', 'The specified method is not allowed against this resource.'));
        }
      })();
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake S3 has no port');
  return {
    url: `http://127.0.0.1:${address.port}`,
    seen,
    objects,
    dropNextPutAnswer: () => void (dropPut = true),
    dropEveryPutAnswer: () => void (dropAllPuts = true),
    failNext: (status, body) => void (failing = { status, body }),
    holdAnswers: () => void (holdingAnswers = true),
    holdBodies: () => void (holdingBodies = true),
    close: () => new Promise<void>((resolve) => {
      release();
      server.closeAllConnections();
      server.close(() => resolve());
    }),
  };
}
