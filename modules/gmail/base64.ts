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

function encode(bytes: Uint8Array, options: { alphabet: Uint8Array; padded: boolean; lines: boolean }): string {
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
  // The output is ASCII, which is the same text in UTF-8.
  return new TextDecoder().decode(out);
}

/** Standard base64, padded. */
export function encodeBase64(bytes: Uint8Array): string {
  return encode(bytes, { alphabet: STANDARD_CODES, padded: true, lines: false });
}

/** Url safe base64, without padding: what Gmail's `raw` field takes. */
export function encodeBase64Url(bytes: Uint8Array): string {
  return encode(bytes, { alphabet: URL_SAFE_CODES, padded: false, lines: false });
}

/** Standard base64, padded, in lines of 76 columns joined by CRLF with none
 *  at the end: a MIME body (RFC 2045). */
export function encodeBase64Lines(bytes: Uint8Array): string {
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
