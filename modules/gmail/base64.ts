// Base64 over bytes, with no Node in it: a module built as a WebAssembly
// component has no `Buffer`, and its host lends neither `btoa` nor `atob`, so
// the table is this file's own. Pinned against `Buffer` by base64.unit.test.ts.

const STANDARD = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const URL_SAFE = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';

/** RFC 2045's ceiling on an encoded line. */
const LINE_COLUMNS = 76;
/** The bytes that make one full line: 3 bytes are 4 columns. */
const LINE_BYTES = (LINE_COLUMNS / 4) * 3;

const codesOf = (alphabet: string): Uint8Array => Uint8Array.from(alphabet, (character) => character.charCodeAt(0));
const STANDARD_CODES = codesOf(STANDARD);
const URL_SAFE_CODES = codesOf(URL_SAFE);

const PAD = 0x3d;
const CR = 0x0d;
const LF = 0x0a;

/** Each character's six bits, for both alphabets; -1 for a character in neither. */
const SEXTETS = (() => {
  const table = new Int8Array(256).fill(-1);
  for (let i = 0; i < 64; i++) {
    table[STANDARD.charCodeAt(i)] = i;
    table[URL_SAFE.charCodeAt(i)] = i;
  }
  return table;
})();

function encode(bytes: Uint8Array, options: { alphabet: Uint8Array; padded: boolean; lines: boolean }): Uint8Array {
  const { alphabet, padded, lines } = options;
  const columns = padded ? Math.ceil(bytes.length / 3) * 4 : Math.ceil((bytes.length * 4) / 3);
  const breaks = lines && columns > 0 ? Math.ceil(columns / LINE_COLUMNS) - 1 : 0;
  const out = new Uint8Array(columns + breaks * 2);
  let at = 0;
  for (let i = 0; i < bytes.length; i += 3) {
    if (lines && i > 0 && i % LINE_BYTES === 0) {
      out[at++] = CR;
      out[at++] = LF;
    }
    const a = bytes[i];
    const b = i + 1 < bytes.length ? bytes[i + 1] : 0;
    const c = i + 2 < bytes.length ? bytes[i + 2] : 0;
    out[at++] = alphabet[a >> 2];
    out[at++] = alphabet[((a & 0x03) << 4) | (b >> 4)];
    if (i + 1 < bytes.length) out[at++] = alphabet[((b & 0x0f) << 2) | (c >> 6)];
    else if (padded) out[at++] = PAD;
    if (i + 2 < bytes.length) out[at++] = alphabet[c & 0x3f];
    else if (padded) out[at++] = PAD;
  }
  return out;
}

// The output is ASCII, which is the same text in UTF-8.
const asText = (ascii: Uint8Array): string => new TextDecoder().decode(ascii);

/** Url safe base64, without padding: what Gmail's `raw` field takes. */
export function encodeBase64Url(bytes: Uint8Array): string {
  return asText(encode(bytes, { alphabet: URL_SAFE_CODES, padded: false, lines: false }));
}

/** Standard base64, padded, in lines of 76 columns joined by CRLF with none
 *  at the end: a MIME body (RFC 2045). */
export function encodeBase64Lines(bytes: Uint8Array): string {
  return asText(encodeBase64LineBytes(bytes));
}

/** How many bytes `encodeBase64LineBytes` gives for this many bytes in. */
export function base64LinesLength(byteCount: number): number {
  const characters = Math.ceil(byteCount / 3) * 4;
  return characters === 0 ? 0 : characters + 2 * (Math.ceil(characters / 76) - 1);
}

/** `encodeBase64Lines` as the ASCII bytes of its text, for a message built from
 *  bytes: it spares the string a large file would otherwise be turned into and
 *  copied from part to part. */
export function encodeBase64LineBytes(bytes: Uint8Array): Uint8Array {
  return encode(bytes, { alphabet: STANDARD_CODES, padded: true, lines: true });
}

/**
 * Bytes of a base64 text in either alphabet, padded or not. As `Buffer` reads
 * it: a character in neither alphabet (a line break, a space) is passed over,
 * and the first `=` ends the text.
 */
export function decodeBase64(text: string): Uint8Array {
  const out = new Uint8Array(Math.floor((text.length * 3) / 4));
  let at = 0;
  let bits = 0;
  let held = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code === PAD) break;
    const sextet = code < 256 ? SEXTETS[code] : -1;
    if (sextet < 0) continue;
    bits = (bits << 6) | sextet;
    held += 6;
    if (held >= 8) {
      held -= 8;
      out[at++] = (bits >> held) & 0xff;
      bits &= (1 << held) - 1;
    }
  }
  return out.slice(0, at);
}

/** A text that would decode to more bytes than the limit it was given; nothing was decoded. */
export class Base64TooLongError extends Error {
  constructor(readonly bytes: number) {
    super(`the text decodes to ${bytes} bytes`);
    this.name = 'Base64TooLongError';
  }
}

const describeCharacter = (code: number): string => `U+${code.toString(16).toUpperCase().padStart(4, '0')}`;

/**
 * The bytes of a base64 text in either alphabet, padded or not, read exactly:
 * line breaks (CR, LF) are removed, and then every character must be in the
 * alphabet, `=` may only end the text (one or two of them, completing the last
 * group of four), and a last group may not be one character. Anything else
 * throws, saying which character and where. Where `decodeBase64` shortens a
 * damaged text without a word, this is for a text whose every byte matters.
 *
 * With a `limit`, a text of more bytes throws `Base64TooLongError` before any
 * byte is made. The bytes are counted from the characters of the alphabet, so
 * line breaks are not counted.
 */
export function decodeBase64Exactly(text: string, options: { limit?: number } = {}): Uint8Array {
  let end = text.length;
  while (end > 0 && (text.charCodeAt(end - 1) === CR || text.charCodeAt(end - 1) === LF)) end--;
  let padding = 0;
  while (end > 0 && text.charCodeAt(end - 1) === PAD) {
    end--;
    padding++;
  }
  let sextets = 0;
  for (let i = 0; i < end; i++) {
    const code = text.charCodeAt(i);
    if (code === CR || code === LF) continue;
    if ((code < 256 ? SEXTETS[code] : -1) < 0) throw new Error(`${describeCharacter(code)} at character ${i + 1} is not in the base64 alphabet`);
    sextets++;
  }
  if (padding > 2) throw new Error(`more than 2 "=" at the end`);
  if (padding > 0 && (sextets + padding) % 4 !== 0) throw new Error(`the padding does not complete the last group of 4`);
  if (sextets % 4 === 1) throw new Error(`a last group of 1 character holds no whole byte`);
  const length = Math.floor((sextets * 3) / 4);
  if (options.limit !== undefined && length > options.limit) throw new Base64TooLongError(length);
  const out = new Uint8Array(length);
  let at = 0;
  let bits = 0;
  let held = 0;
  for (let i = 0; i < end; i++) {
    const sextet = SEXTETS[text.charCodeAt(i)];
    if (sextet < 0) continue;
    bits = (bits << 6) | sextet;
    held += 6;
    if (held >= 8) {
      held -= 8;
      out[at++] = (bits >> held) & 0xff;
      bits &= (1 << held) - 1;
    }
  }
  return out;
}
