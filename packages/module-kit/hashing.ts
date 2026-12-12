// Hashing for a module, the same code in Node and inside a WebAssembly
// component (which has no `crypto`, web or Node). SHA-256 and HMAC SHA-256 are
// @noble/hashes'; everything else here is bytes in, bytes out.

import { hmac } from '@noble/hashes/hmac';
import { sha256 as sha256Of } from '@noble/hashes/sha2';

/** The UTF-8 bytes of `text`; a lone surrogate becomes U+FFFD, as in Node's `Buffer.from(text)`. */
export function utf8(text: string): Uint8Array {
  return new TextEncoder().encode(text);
}

/** The text `bytes` spell in UTF-8. A byte sequence that is not UTF-8 becomes U+FFFD, and a leading byte order mark is kept, as in Node's `buffer.toString('utf-8')`. */
export function fromUtf8(bytes: Uint8Array): string {
  return new TextDecoder('utf-8', { ignoreBOM: true }).decode(bytes);
}

/** SHA-256 of `data`: 32 bytes. */
export function sha256(data: Uint8Array): Uint8Array {
  return sha256Of(data);
}

/** HMAC SHA-256 of `data` under `key` (RFC 2104; any key length, an empty key too): 32 bytes. */
export function hmacSha256(key: Uint8Array, data: Uint8Array): Uint8Array {
  return hmac(sha256Of, key, data);
}

/**
 * Whether two byte arrays hold the same bytes. Arrays of different lengths are
 * different (it does not throw). For arrays of the same length it reads every
 * byte before it answers, so the answer does not depend on where they first
 * differ. JavaScript makes no promise about how long any operation takes, so
 * this is a loop written not to stop early, not a guarantee of constant time.
 */
export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  let difference = 0;
  for (let i = 0; i < a.length; i++) difference |= a[i] ^ b[i];
  return difference === 0;
}

const HEX = '0123456789abcdef';

/** Lower case hex of `bytes`: two characters per byte. */
export function toHex(bytes: Uint8Array): string {
  let out = '';
  for (const byte of bytes) out += HEX[byte >> 4] + HEX[byte & 15];
  return out;
}

/** The bytes `text` spells in hex, either letter case; undefined when it has an odd length or a character that is not a hex digit.
 *  Strict where Node's `Buffer.from(text, 'hex')` is lenient: that one stops at the first bad pair and drops a last odd digit,
 *  and this one refuses the whole text (so does whitespace). A caller that needs Node's reading checks the text first. */
export function fromHex(text: string): Uint8Array | undefined {
  if (text.length % 2 !== 0 || !/^[0-9a-fA-F]*$/.test(text)) return undefined;
  const out = new Uint8Array(text.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(text.slice(2 * i, 2 * i + 2), 16);
  return out;
}

const BASE64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';

/** Standard base64 (RFC 4648 section 4) of `bytes`, with `=` padding. */
export function toBase64(bytes: Uint8Array): string {
  let out = '';
  for (let i = 0; i < bytes.length; i += 3) {
    const chunk = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    out += BASE64[chunk >> 18] + BASE64[(chunk >> 12) & 63];
    out += i + 1 < bytes.length ? BASE64[(chunk >> 6) & 63] : '=';
    out += i + 2 < bytes.length ? BASE64[chunk & 63] : '=';
  }
  return out;
}

/** The bytes standard base64 `text` spells; undefined unless it is padded to a multiple of four, in the standard alphabet.
 *  Strict where Node's `Buffer.from(text, 'base64')` is lenient: that one accepts missing padding, the URL safe alphabet
 *  (`-` and `_`), skips whitespace and any other character, and stops at the first `=`. This refuses all of those. */
export function fromBase64(text: string): Uint8Array | undefined {
  if (text.length % 4 !== 0 || !/^[A-Za-z0-9+/]*={0,2}$/.test(text)) return undefined;
  const padding = text.endsWith('==') ? 2 : text.endsWith('=') ? 1 : 0;
  const out = new Uint8Array((text.length / 4) * 3 - padding);
  let at = 0;
  for (let i = 0; i < text.length; i += 4) {
    let chunk = 0;
    for (let j = 0; j < 4; j++) chunk = (chunk << 6) | (text[i + j] === '=' ? 0 : BASE64.indexOf(text[i + j]));
    for (const shift of [16, 8, 0]) if (at < out.length) out[at++] = (chunk >> shift) & 255;
  }
  return out;
}
