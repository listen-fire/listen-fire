// AWS Signature Version 4 for one S3 request, from the kit's SHA-256 and
// HMAC (the component has no `crypto`). The caller gives every header that is
// to be signed, `host` and `x-amz-content-sha256` and `x-amz-date` among them;
// the answer is the `Authorization` header's value.

import { hmacSha256, sha256, toHex, utf8 } from '@listen-fire/module-kit/hashing';

export interface Signing {
  method: string;
  /** The request's path as sent: each segment already percent encoded once, as S3 wants it. */
  path: string;
  /** The query's names and values, not encoded. */
  query?: Array<[string, string]>;
  /** Every header to sign, any case. */
  headers: Record<string, string>;
  /** Lower case hex SHA-256 of the body (the same text as the `x-amz-content-sha256` header). */
  payloadHash: string;
  /** `YYYYMMDDTHHMMSSZ`. */
  amzDate: string;
  region: string;
  accessKeyId: string;
  secretAccessKey: string;
}

const SERVICE = 's3';

/** RFC 3986 percent encoding of the UTF-8 of `text`: only A-Z a-z 0-9 - _ . ~ stay as they are. */
export function encodeRfc3986(text: string): string {
  let out = '';
  for (const byte of utf8(text)) {
    const character = String.fromCharCode(byte);
    out += /[A-Za-z0-9\-_.~]/.test(character) ? character : `%${byte.toString(16).toUpperCase().padStart(2, '0')}`;
  }
  return out;
}

/** The path of `key` under `bucketPath`: each segment of the key encoded, the slashes kept. */
export function encodedPath(...segments: string[]): string {
  return segments.flatMap((segment) => segment.split('/')).map(encodeRfc3986).join('/');
}

function sign(key: Uint8Array, text: string): Uint8Array {
  return hmacSha256(key, utf8(text));
}

export function authorization(signing: Signing): string {
  const { method, path, headers, payloadHash, amzDate, region, accessKeyId, secretAccessKey } = signing;
  const day = amzDate.slice(0, 8);
  const lowered = Object.entries(headers)
    .map(([name, value]) => [name.toLowerCase(), value.trim().replace(/\s+/g, ' ')] as const)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  const signedHeaders = lowered.map(([name]) => name).join(';');
  const query = (signing.query ?? [])
    .map(([name, value]) => [encodeRfc3986(name), encodeRfc3986(value)] as const)
    .sort(([a, x], [b, y]) => (a < b ? -1 : a > b ? 1 : x < y ? -1 : x > y ? 1 : 0))
    .map(([name, value]) => `${name}=${value}`)
    .join('&');
  const canonical = [method, path, query, `${lowered.map(([name, value]) => `${name}:${value}\n`).join('')}`, signedHeaders, payloadHash].join('\n');
  const scope = `${day}/${region}/${SERVICE}/aws4_request`;
  const toSign = ['AWS4-HMAC-SHA256', amzDate, scope, toHex(sha256(utf8(canonical)))].join('\n');
  const dateKey = sign(utf8(`AWS4${secretAccessKey}`), day);
  const signature = toHex(sign(sign(sign(sign(dateKey, region), SERVICE), 'aws4_request'), toSign));
  return `AWS4-HMAC-SHA256 Credential=${accessKeyId}/${scope}, SignedHeaders=${signedHeaders}, Signature=${signature}`;
}
