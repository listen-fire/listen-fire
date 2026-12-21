// Four readers of an address header line, written from the rule the module
// keeps and from nothing in the module: none imports the parser, the writer or
// the encoded word reader, so none agrees with the writer by construction.
// Each returns every mailbox it finds, in order.
//
// - `standardMailboxes`: RFC 5322 as written. A `\` inside quotes or a comment
//   escapes the next character; an encoded word is never decoded.
// - `decodingMailboxes`: a lenient reader that decodes every encoded word first
//   (Q and B, any charset label, anywhere, inside quotes too), then splits the
//   line on `,` and `;` with no regard for quotes and takes anything of the
//   form x@y.
// - `literalBackslashMailboxes`: RFC 5322 except that a `\` is an ordinary
//   character, so a quoted string ends at the next `"` whatever stands before.
// - `foldingMailboxes`: the decoding reader after it has applied Unicode NFKC
//   to the decoded line, so a full width `＠` or `＜` reads as the plain one.

type Token = { kind: 'quoted' | 'comment' | 'angle' | 'atom'; text: string } | { kind: 'comma' };

interface Tokenizing {
  backslashEscapes: boolean;
}

function readUntilClose(line: string, from: number, close: string, how: Tokenizing): { text: string; next: number } {
  let text = '';
  let at = from;
  while (at < line.length && line[at] !== close) {
    if (how.backslashEscapes && line[at] === '\\') at += 1;
    text += line[at] ?? '';
    at += 1;
  }
  return { text, next: at + 1 };
}

function readComment(line: string, from: number, how: Tokenizing): number {
  let depth = 1;
  let at = from;
  while (at < line.length && depth > 0) {
    const character = line[at];
    if (how.backslashEscapes && character === '\\') at += 1;
    else if (character === '(') depth += 1;
    else if (character === ')') depth -= 1;
    at += 1;
  }
  return at;
}

function tokens(line: string, how: Tokenizing): Token[] {
  const out: Token[] = [];
  let at = 0;
  while (at < line.length) {
    const character = line[at] ?? '';
    if (/\s/.test(character)) {
      at += 1;
    } else if (character === '"') {
      const read = readUntilClose(line, at + 1, '"', how);
      out.push({ kind: 'quoted', text: read.text });
      at = read.next;
    } else if (character === '(') {
      const end = readComment(line, at + 1, how);
      out.push({ kind: 'comment', text: line.slice(at + 1, end - 1) });
      at = end;
    } else if (character === '<') {
      const close = line.indexOf('>', at);
      const end = close < 0 ? line.length : close;
      out.push({ kind: 'angle', text: line.slice(at + 1, end).replace(/\s+/g, '') });
      at = end + 1;
    } else if (character === ',') {
      out.push({ kind: 'comma' });
      at += 1;
    } else {
      let text = '';
      while (at < line.length && !/[\s"(<,]/.test(line[at] ?? '')) {
        text += line[at];
        at += 1;
      }
      out.push({ kind: 'atom', text });
    }
  }
  return out;
}

/** One address of the list: the text in angle brackets if there is any,
 *  otherwise its atoms joined (an addr-spec, comments left out). */
function mailboxesOf(line: string, how: Tokenizing): string[] {
  const found: string[] = [];
  let group: Token[] = [];
  const close = (): void => {
    const angle = group.find((token) => token.kind === 'angle');
    const spec = angle !== undefined && angle.kind === 'angle' ? angle.text : group.map((token) => (token.kind === 'atom' ? token.text : '')).join('');
    if (spec.includes('@')) found.push(spec);
    group = [];
  };
  for (const token of tokens(line, how)) {
    if (token.kind === 'comma') close();
    else group.push(token);
  }
  close();
  return found;
}

export function standardMailboxes(line: string): string[] {
  return mailboxesOf(line, { backslashEscapes: true });
}

export function literalBackslashMailboxes(line: string): string[] {
  return mailboxesOf(line, { backslashEscapes: false });
}

function wordBytes(encoding: string, text: string): Buffer {
  if (encoding.toUpperCase() === 'B') return Buffer.from(text, 'base64');
  const bytes: number[] = [];
  for (let at = 0; at < text.length; at++) {
    const character = text[at] ?? '';
    if (character === '_') bytes.push(0x20);
    else if (character === '=' && /^[0-9A-Fa-f]{2}$/.test(text.slice(at + 1, at + 3))) {
      bytes.push(parseInt(text.slice(at + 1, at + 3), 16));
      at += 2;
    } else bytes.push(character.charCodeAt(0) & 0xff);
  }
  return Buffer.from(bytes);
}

/** Every encoded word decoded, wherever it stands; a charset other than UTF-8
 *  read byte for byte as Latin-1, which keeps every ASCII separator. */
export function decodeEveryEncodedWord(line: string): string {
  return line.replace(/=\?([^?]*)\?([BbQq])\?([^?]*)\?=/g, (_word, charset: string, encoding: string, text: string) => {
    const bytes = wordBytes(encoding, text);
    return /^utf-?8/i.test(charset) ? bytes.toString('utf8') : bytes.toString('latin1');
  });
}

function splitAndFind(decoded: string): string[] {
  return decoded
    .split(/[,;]/)
    .flatMap((piece) => piece.match(/[^\s<>"(),;:[\]]+@[^\s<>"(),;:[\]]+/g) ?? []);
}

export function decodingMailboxes(line: string): string[] {
  return splitAndFind(decodeEveryEncodedWord(line));
}

export function foldingMailboxes(line: string): string[] {
  return splitAndFind(decodeEveryEncodedWord(line).normalize('NFKC'));
}
