// The text of a message that has only an HTML body. It is the shape the
// `html-to-text` package gave (which a component cannot load: see
// `__test__/html-text.unit.test.ts`, which pins this to that package's output):
// blocks are set apart by blank lines, headings are upper case, a link is
// followed by where it goes in square brackets, lists carry their bullets or
// numbers, and lines are wrapped at 80 columns. A table is read as running
// text, and a list inside a list is not indented.

const WIDTH = 80;

const NAMED_ENTITIES: Record<string, string> = {
  amp: '&',
  lt: '<',
  gt: '>',
  quot: '"',
  apos: "'",
  nbsp: ' ',
  copy: '©',
  reg: '®',
  trade: '™',
  hellip: '…',
  mdash: '—',
  ndash: '–',
  lsquo: '‘',
  rsquo: '’',
  ldquo: '“',
  rdquo: '”',
  bull: '•',
  middot: '·',
  euro: '€',
  pound: '£',
  yen: '¥',
  cent: '¢',
};

function decodeEntities(text: string): string {
  return text.replace(/&(?:#(\d+)|#[xX]([0-9a-fA-F]+)|([a-zA-Z][a-zA-Z0-9]*));/g, (whole, decimal?: string, hex?: string, name?: string) => {
    const code = decimal !== undefined ? Number(decimal) : hex !== undefined ? parseInt(hex, 16) : undefined;
    if (code !== undefined) return Number.isInteger(code) && code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : whole;
    return (name !== undefined ? NAMED_ENTITIES[name] : undefined) ?? whole;
  });
}

/** The line breaks a block asks for before and after itself; two blocks side by side get the larger of the two. */
const BLOCKS: Record<string, { before: number; after: number }> = {
  p: { before: 2, after: 2 },
  div: { before: 1, after: 1 },
  h1: { before: 3, after: 2 },
  h2: { before: 3, after: 2 },
  h3: { before: 3, after: 2 },
  h4: { before: 3, after: 2 },
  h5: { before: 3, after: 2 },
  h6: { before: 3, after: 2 },
  ul: { before: 1, after: 2 },
  ol: { before: 1, after: 2 },
  li: { before: 1, after: 1 },
  blockquote: { before: 2, after: 2 },
  pre: { before: 2, after: 2 },
  hr: { before: 2, after: 2 },
};

const SKIPPED = new Set(['script', 'style', 'head', 'title']);
const HEADINGS = new Set(['h1', 'h2', 'h3', 'h4', 'h5', 'h6']);

const TOKEN = /<!--[\s\S]*?-->|<![^>]*>|<(\/?)([a-zA-Z][a-zA-Z0-9]*)((?:[^>"']|"[^"]*"|'[^']*')*)>|[^<]+|</g;

function attribute(attributes: string, name: string): string | undefined {
  const found = new RegExp(`(?:^|\\s)${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i').exec(attributes);
  const value = found?.[1] ?? found?.[2] ?? found?.[3];
  return value === undefined ? undefined : decodeEntities(value);
}

interface ListState {
  ordered: boolean;
  next: number;
}

export function htmlText(html: string): string {
  let out = '';
  // Line breaks the blocks seen since the last text ask for.
  let pending = 0;
  let line = '';
  let preformatted = 0;
  let skipping: string | undefined;
  let heading = 0;
  const quotes: string[] = [];
  const lists: ListState[] = [];
  // The bullet the next line of a list item starts with; the lines after it start with spaces as wide.
  let bullet: string | undefined;
  let indent = '';
  const hrefs: Array<string | undefined> = [];

  const prefixOf = (first: boolean): string => {
    const quote = quotes.join('');
    if (first && bullet !== undefined) return quote + bullet;
    return quote + (bullet !== undefined ? ' '.repeat(bullet.length) : indent);
  };

  const write = (lines: string[]) => {
    if (lines.length === 0) return;
    if (out !== '') out += '\n'.repeat(pending);
    pending = 0;
    out += lines.join('\n');
  };

  const flush = () => {
    const text = preformatted > 0 ? line : line.replace(/^ +| +$/g, '');
    line = '';
    if (text === '') return;
    const lines: string[] = [];
    if (preformatted > 0) {
      for (const [at, part] of text.split('\n').entries()) lines.push(prefixOf(at === 0) + part);
    } else {
      const room = Math.max(WIDTH - prefixOf(true).length, 1);
      let current = '';
      const wrapped: string[] = [];
      for (const word of text.split(' ')) {
        if (current === '') current = word;
        else if (current.length + 1 + word.length > room) {
          wrapped.push(current);
          current = word;
        } else current += ` ${word}`;
      }
      wrapped.push(current);
      for (const [at, part] of wrapped.entries()) lines.push(prefixOf(at === 0) + part);
    }
    write(lines);
    if (bullet !== undefined) {
      indent = ' '.repeat(bullet.length);
      bullet = undefined;
    }
  };

  const addText = (raw: string) => {
    const text = heading > 0 ? raw.toUpperCase() : raw;
    if (preformatted > 0) {
      line += text;
      return;
    }
    line += line === '' || line.endsWith(' ') ? text.replace(/^ /, '') : text;
  };

  const block = (name: string, edge: 'before' | 'after') => {
    const breaks = BLOCKS[name]?.[edge];
    if (breaks === undefined) return;
    flush();
    pending = Math.max(pending, breaks);
  };

  for (const match of html.matchAll(TOKEN)) {
    const [token, closing, rawName, attributes = ''] = match;
    const name = rawName?.toLowerCase();
    if (name === undefined) {
      if (token.startsWith('<!') || skipping !== undefined) continue;
      addText(decodeEntities(preformatted > 0 ? token : token.replace(/[ \t\r\n\f]+/g, ' ')));
      continue;
    }
    if (skipping !== undefined) {
      if (closing === '/' && name === skipping) skipping = undefined;
      continue;
    }
    if (closing === '') {
      if (SKIPPED.has(name)) {
        skipping = name;
        continue;
      }
      switch (name) {
        case 'br':
          flush();
          out += '\n';
          continue;
        case 'hr':
          block(name, 'before');
          line = '-'.repeat(Math.max(WIDTH - quotes.join('').length, 1));
          preformatted += 1;
          flush();
          preformatted -= 1;
          block(name, 'after');
          continue;
        case 'img': {
          const src = attribute(attributes, 'src');
          const alt = attribute(attributes, 'alt');
          if (src !== undefined && src !== '') addText(alt !== undefined && alt !== '' ? `${alt} [${src}]` : `[${src}]`);
          else if (alt !== undefined) addText(alt);
          continue;
        }
        case 'a':
          hrefs.push(attribute(attributes, 'href'));
          continue;
        case 'ul':
        case 'ol':
          block(name, 'before');
          lists.push({ ordered: name === 'ol', next: 1 });
          continue;
        case 'li': {
          block(name, 'before');
          const list = lists[lists.length - 1];
          bullet = list?.ordered === true ? ` ${list.next}. ` : ' * ';
          if (list !== undefined) list.next += 1;
          indent = '';
          continue;
        }
        case 'blockquote':
          block(name, 'before');
          quotes.push('> ');
          continue;
        case 'pre':
          block(name, 'before');
          preformatted += 1;
          continue;
        default:
          if (HEADINGS.has(name)) heading += 1;
          block(name, 'before');
          continue;
      }
    }
    switch (name) {
      case 'a': {
        const href = hrefs.pop();
        if (href !== undefined && href !== '' && !href.startsWith('#')) addText(` [${href.replace(/^mailto:/i, '')}]`);
        continue;
      }
      case 'ul':
      case 'ol':
        lists.pop();
        block(name, 'after');
        continue;
      case 'li':
        block(name, 'after');
        bullet = undefined;
        indent = '';
        continue;
      case 'blockquote':
        block(name, 'after');
        quotes.pop();
        continue;
      case 'pre':
        flush();
        preformatted = Math.max(preformatted - 1, 0);
        block(name, 'after');
        continue;
      default:
        if (HEADINGS.has(name)) {
          flush();
          heading = Math.max(heading - 1, 0);
        }
        block(name, 'after');
        continue;
    }
  }
  flush();
  return out;
}
