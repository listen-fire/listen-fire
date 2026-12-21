// RFC 2047 encoded words: how a header carries text outside ASCII. The writer
// makes one in UTF-8, base64; the reader takes the forms mail programs write.

import { toBase64 } from 'module-kit/hashing';

import { decodeBase64Exactly } from './base64';

const utf8 = (value: string): Uint8Array => new TextEncoder().encode(value);

export function encodedWord(value: string): string {
  return `=?UTF-8?B?${toBase64(utf8(value))}?=`;
}

const ENCODED_WORD = /^=\?([^?*]+)(?:\*[^?]*)?\?([BbQq])\?([^?\s]*)\?=$/;

/** UTF-8 is what the writer makes; US-ASCII is a subset of it. A word in any
 *  other charset is left as written rather than read wrongly. */
const READABLE_CHARSET = /^(?:utf-8|us-ascii)$/i;

function qBytes(text: string): Uint8Array | undefined {
  const bytes: number[] = [];
  for (let i = 0; i < text.length; i++) {
    const character = text[i] ?? '';
    if (character === '_') bytes.push(0x20);
    else if (character === '=') {
      const hex = text.slice(i + 1, i + 3);
      if (!/^[0-9A-Fa-f]{2}$/.test(hex)) return undefined;
      bytes.push(parseInt(hex, 16));
      i += 2;
    } else if (character.charCodeAt(0) > 0x20 && character.charCodeAt(0) < 0x7f) bytes.push(character.charCodeAt(0));
    else return undefined;
  }
  return Uint8Array.from(bytes);
}

function bBytes(text: string): Uint8Array | undefined {
  try {
    return decodeBase64Exactly(text);
  } catch {
    return undefined;
  }
}

function decodedWord(word: string): string | undefined {
  const match = ENCODED_WORD.exec(word);
  if (!match || !READABLE_CHARSET.test(match[1] ?? '')) return undefined;
  const text = match[3] ?? '';
  const bytes = (match[2] ?? '').toUpperCase() === 'B' ? bBytes(text) : qBytes(text);
  return bytes === undefined ? undefined : new TextDecoder('utf-8').decode(bytes);
}

/** A phrase or a comment as a reader shows it: each encoded word decoded, and
 *  the blank between two encoded words dropped (RFC 2047 section 6.2). */
export function decodeEncodedWords(text: string): string {
  let out = '';
  let blank = '';
  let afterWord = false;
  for (const token of text.split(/(\s+)/)) {
    if (token === '') continue;
    if (/^\s+$/.test(token)) {
      blank = token;
      continue;
    }
    const decoded = decodedWord(token);
    out += decoded !== undefined && afterWord ? decoded : `${blank}${decoded ?? token}`;
    afterWord = decoded !== undefined;
    blank = '';
  }
  return out;
}
