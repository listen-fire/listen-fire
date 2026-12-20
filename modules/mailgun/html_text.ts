// The text of a message that has only an HTML body. A component cannot load the
// `html-to-text` package, so this reads the HTML in one forward pass and lays
// the text out the way that package's defaults did (the differences that remain
// are listed in `__test__/html-text-corpus.unit.test.ts` and the changeset).
//
// Layout: a block (paragraph, division, heading, list, quotation, rule, table)
// is set apart by blank lines; the blank lines between two blocks are the larger
// of what the first asks for after itself and the second before itself, and a
// block that begins with another block takes that inner block's "before". A
// heading is upper case, a link is followed by its address in square brackets,
// a list item carries its bullet or number with the lines under it indented, a
// quotation puts "> " before each line, and lines are wrapped at 80 columns.
//
// The time is linear in the input: the scan moves forward only, and anything
// that would need a second look at the same text (a tag with no end, a comment
// with no end, a quote with no closing quote) is settled once for the rest of
// the input.

import { decodeEntities } from './html_entities';

const WIDTH = 80;
const MIN_WIDTH = 20;
// What the package cut its input at; the text says so when it was cut. The output's cap is the install's
// setting `body_text_characters`, this by default.
const MAX_INPUT = 1 << 24;
export const BODY_TEXT_CHARACTERS_DEFAULT = 1 << 24;
/** The most an install may raise it to: the layout holds a small multiple of it in memory. */
export const BODY_TEXT_CHARACTERS_MOST = 1 << 26;
const MAX_QUOTE_DEPTH = 16;
const MAX_LIST_DEPTH = 16;
// Blocks open at once; a deeper one reads as part of the block around it.
const MAX_FRAMES = 2000;

/** The line a cut body ends with, where a program reads it: it says how far the text goes and what sets that. */
function cutNotice(input: { limit: number; setByTheSetting: boolean }): string {
  const setting = input.setByTheSetting ? ' The setting body_text_characters sets this limit.' : '';
  return `\n\n[The rest of this message is not shown: it is longer than ${input.limit} characters.${setting}]`;
}

const WORD = /[^ \t\r\n\f​]+/g;
const HAS_WORD = /[^ \t\r\n\f​]/;
const WHITESPACE = /[ \t\r\n\f​]/;

interface Spacing {
  before: number;
  after: number;
}

const BLOCK_ONE: Spacing = { before: 1, after: 1 };
const BLOCK_TWO: Spacing = { before: 2, after: 2 };
const HEADING_HIGH: Spacing = { before: 3, after: 2 };

const BLOCKS = new Map<string, Spacing>([
  ...['article', 'aside', 'div', 'footer', 'form', 'header', 'main', 'nav', 'section'].map((name): [string, Spacing] => [name, BLOCK_ONE]),
  ...['p', 'table', 'h4', 'h5', 'h6'].map((name): [string, Spacing] => [name, BLOCK_TWO]),
  ...['h1', 'h2', 'h3'].map((name): [string, Spacing] => [name, HEADING_HIGH]),
]);
const HEADINGS = new Set(['h1', 'h2', 'h3', 'h4', 'h5', 'h6']);
const VOID = new Set(['area', 'base', 'basefont', 'br', 'col', 'command', 'embed', 'frame', 'hr', 'img', 'input', 'isindex', 'keygen', 'link', 'meta', 'param', 'source', 'track', 'wbr']);

const FORM_TAGS = new Set(['input', 'option', 'optgroup', 'select', 'button', 'datalist', 'textarea']);
const P_TAG = new Set(['p']);
const DD_DT = new Set(['dd', 'dt']);
const RT_RP = new Set(['rt', 'rp']);
const TABLE_SECTION = new Set(['thead', 'tbody']);
/** What a start tag closes when it is the innermost open element (as HTML parsers do). */
const OPEN_CLOSES = new Map<string, Set<string>>([
  ['tr', new Set(['tr', 'th', 'td'])],
  ['th', new Set(['th'])],
  ['td', new Set(['thead', 'th', 'td'])],
  ['body', new Set(['head', 'link', 'script'])],
  ['li', new Set(['li'])],
  ['option', new Set(['option'])],
  ['optgroup', new Set(['optgroup', 'option'])],
  ['dd', DD_DT],
  ['dt', DD_DT],
  ['rt', RT_RP],
  ['rp', RT_RP],
  ['tbody', TABLE_SECTION],
  ['tfoot', TABLE_SECTION],
  ...['select', 'input', 'output', 'button', 'datalist', 'textarea'].map((name): [string, Set<string>] => [name, FORM_TAGS]),
  ...['p', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'address', 'article', 'aside', 'blockquote', 'details', 'div', 'dl', 'fieldset', 'figcaption', 'figure', 'footer', 'form', 'header', 'hr', 'main', 'nav', 'ol', 'pre', 'section', 'table', 'ul'].map(
    (name): [string, Set<string>] => [name, P_TAG],
  ),
]);

/** What the scan reports; a method returns true to end the scan. */
interface Sink {
  text(text: string): boolean | void;
  open(tag: { name: string; attributes: string; at: number }): boolean | void;
  close(name: string): boolean | void;
}

function isLetter(code: number): boolean {
  return (code >= 65 && code <= 90) || (code >= 97 && code <= 122);
}

function isNameChar(code: number): boolean {
  return isLetter(code) || (code >= 48 && code <= 57);
}

/** Where the content of a `script` or `style` element ends: after its closing tag, or at the end. */
function afterRawText(html: string, from: number, name: string): number {
  let at = from;
  while (true) {
    const close = html.indexOf('</', at);
    if (close === -1) return html.length;
    if (html.slice(close + 2, close + 2 + name.length).toLowerCase() === name) {
      const end = html.indexOf('>', close);
      return end === -1 ? html.length : end + 1;
    }
    at = close + 2;
  }
}

function scan(html: string, from: number, sink: Sink): void {
  const length = html.length;
  const lastClose = html.lastIndexOf('>');
  // Whether a quote in a tag hides a `>`. Once a quote has no partner, or hides
  // the last `>`, quotes stop counting for the rest of the input.
  let quotesCount = true;
  let textFrom = from;
  let at = from;
  const emit = (upTo: number): boolean => (upTo > textFrom ? sink.text(html.slice(textFrom, upTo)) === true : false);

  while (true) {
    const open = html.indexOf('<', at);
    if (open === -1) break;
    if (html.startsWith('<!--', open)) {
      const end = html.indexOf('-->', open + 4);
      if (emit(open)) return;
      if (end === -1) return;
      at = textFrom = end + 3;
      continue;
    }
    const next = html.charCodeAt(open + 1);
    if (open > lastClose) {
      // A tag that the input ends inside is dropped; a `<` that starts no tag is text.
      if (isLetter(next) || next === 33 || next === 63 || (next === 47 && isLetter(html.charCodeAt(open + 2)))) {
        emit(open);
        return;
      }
      at = open + 1;
      continue;
    }
    if (next === 33 || next === 63) {
      if (emit(open)) return;
      at = textFrom = html.indexOf('>', open + 2) + 1;
      continue;
    }
    const closing = next === 47;
    const nameStart = closing ? open + 2 : open + 1;
    if (!isLetter(html.charCodeAt(nameStart))) {
      at = open + 1;
      continue;
    }
    let nameEnd = nameStart + 1;
    while (nameEnd < length && isNameChar(html.charCodeAt(nameEnd))) nameEnd += 1;
    const name = html.slice(nameStart, nameEnd).toLowerCase();
    let end = -1;
    if (!closing && quotesCount) {
      for (let i = nameEnd; i < length; i += 1) {
        const code = html.charCodeAt(i);
        if (code === 62) {
          end = i;
          break;
        }
        if (code === 34 || code === 39) {
          const partner = html.indexOf(html[i] ?? '', i + 1);
          if (partner === -1) break;
          i = partner;
        }
      }
      if (end === -1) quotesCount = false;
    }
    if (end === -1) end = html.indexOf('>', nameEnd);
    if (emit(open)) return;
    const attributes = html.slice(nameEnd, end);
    at = textFrom = end + 1;
    if (closing) {
      if (sink.close(name) === true) return;
    } else if (name === 'script' || name === 'style') {
      at = textFrom = afterRawText(html, end + 1, name);
    } else if (sink.open({ name, attributes, at: open }) === true) return;
  }
  emit(length);
}

/** Where the first `<body>` begins; the package reads only what a body holds. */
function bodyStart(html: string): number {
  let found = 0;
  scan(html, 0, {
    text: () => undefined,
    close: () => undefined,
    open: ({ name, at }) => {
      if (name !== 'body') return false;
      found = at;
      return true;
    },
  });
  return found;
}

/** The values of the attributes asked for, the first of each name, entities decoded. */
function attributesOf(source: string, wanted: readonly string[]): Map<string, string> {
  const found = new Map<string, string>();
  let at = 0;
  const length = source.length;
  while (at < length && found.size < wanted.length) {
    while (at < length && (WHITESPACE.test(source[at] ?? '') || source[at] === '/')) at += 1;
    const nameStart = at;
    while (at < length && !WHITESPACE.test(source[at] ?? '') && source[at] !== '=' && source[at] !== '/') at += 1;
    const name = source.slice(nameStart, at).toLowerCase();
    while (at < length && WHITESPACE.test(source[at] ?? '')) at += 1;
    let value = '';
    if (source[at] === '=') {
      at += 1;
      while (at < length && WHITESPACE.test(source[at] ?? '')) at += 1;
      const quote = source[at];
      if (quote === '"' || quote === "'") {
        const partner = source.indexOf(quote, at + 1);
        const end = partner === -1 ? length : partner;
        value = source.slice(at + 1, end);
        at = end + 1;
      } else {
        const valueStart = at;
        while (at < length && !WHITESPACE.test(source[at] ?? '')) at += 1;
        value = source.slice(valueStart, at);
      }
    }
    if (name !== '' && wanted.includes(name) && !found.has(name)) found.set(name, decodeEntities(value));
    if (at === nameStart) at += 1;
  }
  return found;
}

interface Part {
  breaks: number;
  prefix: string;
  text: string;
}

/** A block of text being laid out; blocks nest, each closed block's text joining its parent's. */
interface Frame {
  kind: 'block' | 'list' | 'item';
  /** Line breaks wanted between this block and what comes before it. */
  leading: number;
  /** Line breaks the last thing inside asked for after itself. */
  stash: number;
  raw: string;
  /** The inline text: lines already ended by a break, then the one being written. */
  lines: string[];
  line: string;
  /** Whether white space came after the last word, which decides if the next piece joins it. */
  space: boolean;
  width: number;
  /** Characters every line of this block will gain from the quotes and list items around it. */
  indent: number;
  pre: boolean;
  parts: Part[];
  prefix: string;
  nested: boolean;
  ordered: boolean;
  next: number;
  numbering: string;
}

function newFrame(kind: Frame['kind'], options: { leading: number; width: number; indent: number; pre: boolean }): Frame {
  return {
    kind,
    leading: options.leading,
    stash: 0,
    raw: '',
    lines: [],
    line: '',
    space: false,
    width: options.width,
    indent: options.indent,
    pre: options.pre,
    parts: [],
    prefix: '',
    nested: false,
    ordered: false,
    next: 1,
    numbering: '1',
  };
}

function wrap(line: string, width: number): string {
  if (line.length <= width) return line;
  const wrapped: string[] = [];
  let current = '';
  for (const word of line.split(' ')) {
    if (current === '') current = word;
    else if (current.length + 1 + word.length > width) {
      wrapped.push(current);
      current = word;
    } else current += ` ${word}`;
  }
  wrapped.push(current);
  return wrapped.join('\n');
}

function isEmpty(frame: Frame): boolean {
  return frame.lines.length === 0 && frame.line === '';
}

function textOf(frame: Frame): string {
  if (isEmpty(frame)) return frame.raw;
  return frame.raw + [...frame.lines, frame.line].map((line) => wrap(line, frame.width)).join('\n');
}

function startNewLine(frame: Frame, count: number): void {
  frame.lines.push(frame.line);
  for (let i = 1; i < count; i += 1) frame.lines.push('');
  frame.line = '';
}

function clearInline(frame: Frame): void {
  frame.lines = [];
  frame.line = '';
}

/** Add finished text to a block; text added to an empty block also sets how far that block sits from what is before it. */
function addText(frame: Frame, added: { text: string; leading: number; trailing: number }): void {
  if (frame.kind === 'list') {
    addPart(frame, { prefix: '', text: added.text, leading: added.leading });
    frame.stash = added.trailing;
    return;
  }
  const before = textOf(frame);
  const breaks = Math.max(frame.stash, added.leading);
  clearInline(frame);
  if (before !== '') frame.raw = before + '\n'.repeat(breaks) + added.text;
  else {
    frame.raw = added.text;
    frame.leading = breaks;
  }
  frame.stash = added.trailing;
}

/** Text a list got that is not inside an item becomes an item with no bullet. */
function flushStray(list: Frame): void {
  if (isEmpty(list)) return;
  pushPart(list, { prefix: '', text: textOf(list), leading: 1 });
  clearInline(list);
}

function pushPart(list: Frame, part: { prefix: string; text: string; leading: number }): void {
  const breaks = Math.max(list.stash, part.leading);
  if (list.parts.length === 0) list.leading = breaks;
  list.parts.push({ breaks, prefix: part.prefix, text: part.text });
}

function addPart(list: Frame, part: { prefix: string; text: string; leading: number }): void {
  flushStray(list);
  pushPart(list, part);
}

function trimNewlines(text: string): string {
  let start = 0;
  let end = text.length;
  while (start < end && text[start] === '\n') start += 1;
  while (end > start && text[end - 1] === '\n') end -= 1;
  return text.slice(start, end);
}

function quoted(text: string): string {
  return trimNewlines(text)
    .split('\n')
    .map((line) => `> ${line}`)
    .join('\n');
}

const ROMAN_ONES = ['I', 'X', 'C', 'M'];
const ROMAN_FIVES = ['V', 'L', 'D'];

function roman(value: number): string {
  return [...String(value)]
    .map((digit) => Number(digit))
    .reverse()
    .map((digit, place) =>
      digit % 5 < 4 ? (digit < 5 ? '' : (ROMAN_FIVES[place] ?? '')) + (ROMAN_ONES[place] ?? '').repeat(digit % 5) : (ROMAN_ONES[place] ?? '') + (digit < 5 ? (ROMAN_FIVES[place] ?? '') : (ROMAN_ONES[place + 1] ?? '')),
    )
    .reverse()
    .join('');
}

function letters(value: number, first: 'a' | 'A'): string {
  const base = first.charCodeAt(0);
  let rest = value;
  let out = '';
  while (rest > 0) {
    rest -= 1;
    out = String.fromCharCode(base + (rest % 26)) + out;
    rest = Math.floor(rest / 26);
  }
  return out;
}

function itemNumber(value: number, numbering: string): string {
  switch (numbering) {
    case 'a':
      return letters(value, 'a');
    case 'A':
      return letters(value, 'A');
    case 'i':
      return roman(value).toLowerCase();
    case 'I':
      return roman(value);
    default:
      return String(value);
  }
}

type Kind = 'inline' | 'block' | 'quote' | 'heading' | 'list' | 'item' | 'anchor';

interface Open {
  name: string;
  kind: Kind;
  href: string;
  words: number;
}

/**
 * The text of a body, and how many characters the layout has produced. Every
 * line counts with the quote and list prefixes it will gain when its blocks
 * close, so the scan stops when that count reaches `cap`, before any block
 * holds a larger text than a small multiple of the cap.
 */
function layout(html: string, options: { from: number; cap: number }): { text: string; produced: number; stopped: boolean } {
  const { from, cap } = options;
  const root = newFrame('block', { leading: 1, width: WIDTH, indent: 0, pre: false });
  const frames: Frame[] = [root];
  const stack: Open[] = [];
  const counts = new Map<string, number>();
  let quoteDepth = 0;
  let listDepth = 0;
  let upper = 0;
  // Words added so far; a link whose text added none shows its address bare.
  let words = 0;
  let dropping = false;
  let produced = 0;

  const top = (): Frame => frames[frames.length - 1] ?? root;

  const newLine = (frame: Frame, count: number): void => {
    startNewLine(frame, count);
    produced += count * (frame.indent + 1);
  };

  const addInline = (text: string, options: { transformed: boolean }): void => {
    const frame = top();
    if (frame.pre) {
      frame.raw += text;
      produced += text.length + frame.indent * countLines(text);
      return;
    }
    if (text === '') return;
    produced += text.length + Math.ceil(text.length / frame.width) * frame.indent;
    const hasWords = HAS_WORD.test(text);
    if (frame.stash > 0 && !hasWords) return;
    if (frame.stash > 0) newLine(frame, frame.stash);
    const joins = !frame.space && !WHITESPACE.test(text[0] ?? '');
    let first = true;
    for (const match of text.matchAll(WORD)) {
      const word = options.transformed && upper > 0 ? match[0].toUpperCase() : match[0];
      if (options.transformed) words += 1;
      if (first && joins) frame.line += word;
      else frame.line = frame.line === '' ? word : `${frame.line} ${word}`;
      first = false;
    }
    frame.space = (frame.space && !hasWords) || WHITESPACE.test(text[text.length - 1] ?? '');
    frame.stash = 0;
  };

  const openBlock = (options: { leading: number; reserved?: number; pre?: boolean }): void => {
    const parent = top();
    const frame = newFrame('block', {
      leading: options.leading,
      width: Math.max(MIN_WIDTH, parent.width - (options.reserved ?? 0)),
      indent: parent.indent + (options.reserved ?? 0),
      pre: options.pre === true || parent.pre,
    });
    frames.push(frame);
  };

  const closeBlock = (options: { trailing: number; transform?: (text: string) => string }): void => {
    const frame = frames.pop();
    if (frame === undefined) return;
    const text = textOf(frame);
    addText(top(), { text: options.transform === undefined ? text : options.transform(text), leading: frame.leading, trailing: Math.max(frame.stash, options.trailing) });
  };

  const closeList = (): void => {
    const list = frames.pop();
    if (list === undefined) return;
    flushStray(list);
    const prefixWidth = list.parts.reduce((widest, part) => Math.max(widest, part.prefix.length), 0);
    const indent = `\n${' '.repeat(prefixWidth)}`;
    let text = '';
    for (const [at, part] of list.parts.entries()) {
      if (at > 0) text += '\n'.repeat(part.breaks);
      text += part.prefix.padEnd(prefixWidth) + part.text.replace(/\n/g, indent);
    }
    if (text !== '') addText(top(), { text, leading: list.leading, trailing: list.nested ? 1 : 2 });
  };

  const closeItem = (): void => {
    const item = frames.pop();
    if (item === undefined) return;
    const list = top();
    const text = textOf(item);
    // An item with text was counted as that text was added; an empty one still costs its marker and every quote prefix.
    if (text === '') produced += item.indent + 1;
    addPart(list, { prefix: item.prefix, text, leading: item.leading });
    list.stash = Math.max(item.stash, 1);
  };

  const closeEntry = (entry: Open): void => {
    counts.set(entry.name, (counts.get(entry.name) ?? 1) - 1);
    switch (entry.kind) {
      case 'inline':
        return;
      case 'anchor':
        addInline(words === entry.words ? entry.href : ` [${entry.href}]`, { transformed: false });
        return;
      case 'heading': {
        upper -= 1;
        closeBlock({ trailing: BLOCKS.get(entry.name)?.after ?? 2 });
        return;
      }
      case 'block':
        closeBlock({ trailing: BLOCKS.get(entry.name)?.after ?? 2 });
        return;
      case 'quote':
        quoteDepth -= 1;
        closeBlock({ trailing: 2, transform: quoted });
        return;
      case 'list':
        listDepth -= 1;
        closeList();
        return;
      case 'item':
        closeItem();
        return;
      default: {
        const unreachable: never = entry.kind;
        throw new Error(`unhandled element kind ${String(unreachable)}`);
      }
    }
  };

  const popEntry = (): void => {
    const entry = stack.pop();
    if (entry !== undefined) closeEntry(entry);
  };

  const formatOpen = (name: string, attributes: string, parent: string | undefined): Pick<Open, 'kind' | 'href'> => {
    if (name === 'a') {
      const href = attributesOf(attributes, ['href']).get('href')?.replace(/^mailto:/, '') ?? '';
      return href === '' || href.startsWith('#') ? { kind: 'inline', href: '' } : { kind: 'anchor', href };
    }
    return { kind: formatFrame(name, attributes, parent), href: '' };
  };

  const formatFrame = (name: string, attributes: string, parent: string | undefined): Kind => {
    if (frames.length >= MAX_FRAMES) return 'inline';
    if (name === 'ul' || name === 'ol') {
      if (listDepth >= MAX_LIST_DEPTH) return 'inline';
      const list = newFrame('list', { leading: 2, width: top().width, indent: top().indent, pre: top().pre });
      const given = attributesOf(attributes, ['start', 'type']);
      list.nested = parent === 'li';
      list.ordered = name === 'ol';
      list.next = Number(given.get('start') ?? '1');
      list.numbering = given.get('type') ?? '1';
      frames.push(list);
      listDepth += 1;
      return 'list';
    }
    if (name === 'li') {
      const list = top();
      if (list.kind !== 'list') return 'inline';
      const prefix = list.ordered ? ` ${itemNumber(list.next, list.numbering)}. ` : ' * ';
      list.next += 1;
      const shown = list.nested ? prefix.trimStart() : prefix;
      const item = newFrame('item', { leading: 1, width: Math.max(MIN_WIDTH, list.width - shown.length), indent: list.indent + shown.length, pre: list.pre });
      item.prefix = shown;
      frames.push(item);
      return 'item';
    }
    if (name === 'blockquote') {
      if (quoteDepth >= MAX_QUOTE_DEPTH) {
        openBlock({ leading: 2 });
        return 'block';
      }
      quoteDepth += 1;
      openBlock({ leading: 2, reserved: 2 });
      return 'quote';
    }
    if (name === 'pre') {
      openBlock({ leading: 2, pre: true });
      return 'block';
    }
    const spacing = BLOCKS.get(name);
    if (spacing === undefined) return 'inline';
    openBlock({ leading: spacing.before });
    if (HEADINGS.has(name)) {
      upper += 1;
      return 'heading';
    }
    return 'block';
  };

  const open = (name: string, attributes: string): void => {
    const closes = OPEN_CLOSES.get(name);
    if (closes !== undefined) {
      while (stack.length > 0 && closes.has(stack[stack.length - 1]?.name ?? '')) popEntry();
    }
    if (VOID.has(name)) {
      formatVoid(name, attributes);
      return;
    }
    const format = formatOpen(name, attributes, stack[stack.length - 1]?.name);
    stack.push({ name, kind: format.kind, href: format.href, words });
    counts.set(name, (counts.get(name) ?? 0) + 1);
  };

  const formatVoid = (name: string, attributes: string): void => {
    if (name === 'br') {
      const frame = top();
      if (frame.pre) {
        frame.raw += '\n';
        produced += frame.indent + 1;
      } else newLine(frame, 1);
      return;
    }
    if (name === 'hr') {
      openBlock({ leading: 2 });
      addInline('-'.repeat(WIDTH), { transformed: true });
      closeBlock({ trailing: 2 });
      return;
    }
    if (name === 'img') {
      const given = attributesOf(attributes, ['src', 'alt']);
      const src = given.get('src') ?? '';
      const alt = given.get('alt') ?? '';
      addInline(src === '' ? alt : alt === '' ? `[${src}]` : `${alt} [${src}]`, { transformed: false });
    }
  };

  const close = (name: string): void => {
    if (name === 'br') {
      open('br', '');
      return;
    }
    if (VOID.has(name)) return;
    if ((counts.get(name) ?? 0) === 0) {
      if (name === 'p') {
        open('p', '');
        close('p');
      }
      return;
    }
    while (stack.length > 0) {
      const entry = stack[stack.length - 1];
      popEntry();
      if (entry?.name === name) break;
    }
  };

  scan(html, from, {
    text: (text) => {
      if (!dropping) addInline(decodeEntities(text), { transformed: true });
      return produced >= cap;
    },
    open: ({ name, attributes }) => {
      if (name === 'body') dropping = false;
      if (!dropping) open(name, attributes);
      return produced >= cap;
    },
    close: (name) => {
      if (dropping) return produced >= cap;
      close(name);
      if (name === 'body') dropping = true;
      return produced >= cap;
    },
  });
  while (stack.length > 0) popEntry();
  while (frames.length > 1) {
    const frame = frames.pop();
    if (frame !== undefined) addText(top(), { text: textOf(frame), leading: frame.leading, trailing: frame.stash });
  }
  return { text: textOf(root), produced, stopped: produced >= cap };
}

function countLines(text: string): number {
  let lines = 0;
  for (let at = text.indexOf('\n'); at !== -1; at = text.indexOf('\n', at + 1)) lines += 1;
  return lines;
}

/**
 * The text of an HTML body, with `produced`, the count the layout kept as it
 * went; a body that fills the output cap (`cap` characters), or whose HTML is
 * longer than the larger of 16 MiB and the cap, is read as far as that and says
 * so.
 */
export function htmlTextWithin(html: string, options: { cap: number }): { text: string; produced: number; cut: boolean } {
  const inputLimit = Math.max(MAX_INPUT, options.cap);
  const tooLong = html.length > inputLimit;
  const input = tooLong ? html.slice(0, inputLimit) : html;
  const laid = layout(input, { from: bodyStart(input), cap: options.cap });
  const filled = laid.stopped || laid.text.length > options.cap;
  const text = laid.text.length > options.cap ? laid.text.slice(0, options.cap) : laid.text;
  const cut = filled || tooLong;
  const notice = filled ? cutNotice({ limit: options.cap, setByTheSetting: true }) : cutNotice({ limit: inputLimit, setByTheSetting: options.cap >= MAX_INPUT });
  return { text: cut ? text + notice : text, produced: laid.produced, cut };
}

/** The text of an HTML body, cut at `cap` characters (`body_text_characters`) and saying so. */
export function htmlText(html: string, options: { cap?: number } = {}): string {
  return htmlTextWithin(html, { cap: options.cap ?? BODY_TEXT_CHARACTERS_DEFAULT }).text;
}
