// The converter reads mail from anyone, so what it does with hostile HTML and
// with references and nesting is pinned here: linear time on inputs of 2 MB,
// a bound on the input, on quotation depth and on the width a line may shrink
// to, and which character references decode.

import { decodeEntities } from '../html_entities';
import { htmlText, htmlTextWithin } from '../html_text';

const TWO_MB = 2_000_000;

function within(limitMs: number, run: () => void): void {
  const started = Date.now();
  run();
  expect(Date.now() - started).toBeLessThan(limitMs);
}

describe('hostile HTML takes time in step with its size', () => {
  it('a tag that never ends, over and over', () => {
    within(2000, () => expect(htmlText('<a '.repeat(TWO_MB / 3))).toBe(''));
  });

  it('a comment that never ends, over and over', () => {
    within(2000, () => expect(htmlText('<!--'.repeat(TWO_MB / 4))).toBe(''));
  });

  it('a quote that never closes inside tags that do', () => {
    within(2000, () => htmlText(`${'<a "'.repeat(TWO_MB / 4)}>text`));
  });

  it('a run of non breaking spaces', () => {
    within(2000, () => expect(htmlText('&nbsp;'.repeat(Math.floor(TWO_MB / 6))).length).toBe(Math.floor(TWO_MB / 6)));
  });

  it('a run of spaces written as references', () => {
    within(2000, () => expect(htmlText(`x${'&#32;'.repeat(TWO_MB / 5)}y`)).toBe('x y'));
  });

  it('200,000 divisions inside each other', () => {
    within(2000, () => expect(htmlText(`${'<div>'.repeat(200_000)}deep${'</div>'.repeat(200_000)}`)).toBe('deep'));
  });

  it('end tags with nothing to end', () => {
    within(2000, () => htmlText(`a${'</b>'.repeat(TWO_MB / 4)}`));
  });

  it('lists inside lists, 100,000 deep', () => {
    within(2000, () => htmlText(`${'<ul><li>'.repeat(100_000)}x`));
  });

  it('a tag with a 2 MB attribute list', () => {
    within(2000, () => expect(htmlText(`<a href="https://x.example" ${'data-x="1" '.repeat(TWO_MB / 11)}>link</a>`)).toBe('link [https://x.example]'));
  });
});

describe('what is bounded', () => {
  it('reads 16 MiB of input and says the rest was left out', () => {
    const text = htmlText('x'.repeat((1 << 24) + 10));
    expect(text.startsWith('x'.repeat(1 << 24))).toBe(true);
    expect(text.endsWith('it is longer than 16777216 characters. The setting body_text_characters sets this limit.]')).toBe(true);
    expect(text.length).toBeLessThan((1 << 24) + 200);
  });

  it('cuts at the cap it is given and names it', () => {
    const text = htmlText('<p>0123456789</p>'.repeat(10), { cap: 50 });
    expect(text.endsWith('\n\n[The rest of this message is not shown: it is longer than 50 characters. The setting body_text_characters sets this limit.]')).toBe(true);
    expect(text.indexOf('\n\n[The rest')).toBe(50);
  });

  it('reads more than 16 MiB when the cap is raised past it, and a body of that size is not cut', () => {
    const text = htmlText('x'.repeat((1 << 24) + 10), { cap: 1 << 25 });
    expect(text.length).toBe((1 << 24) + 10);
  });

  it('says nothing of the kind for an input within the bound', () => {
    expect(htmlText('<p>fine</p>')).toBe('fine');
  });

  it('10,000 quotations inside each other give a bounded text', () => {
    const text = htmlText(`${'<blockquote>'.repeat(10_000)}the line${'</blockquote>'.repeat(10_000)}`);
    expect(text).toBe(`${'> '.repeat(16)}the line`);
  });

  it('quotation lines keep room to be read', () => {
    const words = 'word '.repeat(200);
    const text = htmlText(`${'<blockquote>'.repeat(16)}${'<ul><li>'.repeat(16)}${words}`);
    const lines = text.split('\n');
    expect(lines.length).toBeLessThan(120);
    expect(lines.every((line) => line.replace(/^[> *]+/, '').length >= 4 || line.trim() === '')).toBe(true);
  });
});

describe('the output is counted as it is produced', () => {
  const CAP = 100_000;
  const nest = (inner: string): string => `${'<blockquote><ul><li>'.repeat(16)}${inner}${'</li></ul></blockquote>'.repeat(16)}`;

  it('breaks inside 16 quotes and 16 lists stop the scan at the cap, with the notice', () => {
    const result = htmlTextWithin(nest('<br>'.repeat(200_000)), { cap: CAP });
    expect(result.cut).toBe(true);
    expect(result.text.endsWith('[The rest of this message is not shown: it is longer than 100000 characters. The setting body_text_characters sets this limit.]')).toBe(true);
    // The count stops within one step of the cap, not at the 16 million the whole input would have made.
    expect(result.produced).toBeGreaterThanOrEqual(CAP);
    expect(result.produced).toBeLessThan(CAP + 1000);
  });

  it('empty list items inside 16 quotes and 16 lists stop the scan at the cap, with the notice', () => {
    const result = htmlTextWithin(nest('<li></li>'.repeat(50_000)), { cap: CAP });
    expect(result.cut).toBe(true);
    expect(result.text.endsWith('[The rest of this message is not shown: it is longer than 100000 characters. The setting body_text_characters sets this limit.]')).toBe(true);
    expect(result.produced).toBeGreaterThanOrEqual(CAP);
    expect(result.produced).toBeLessThan(CAP + 1000);
  });

  it('an input under the cap is not cut', () => {
    const result = htmlTextWithin(nest('<br>'.repeat(100)), { cap: CAP });
    expect(result.cut).toBe(false);
    expect(result.produced).toBeLessThan(CAP);
  });
});

describe('character references', () => {
  it('names of Latin-1, symbols, Greek, arrows and punctuation decode', () => {
    expect(decodeEntities('&eacute;&Eacute;&uuml;&szlig;&laquo;&raquo;&rarr;&larr;&harr;&hArr;&alpha;&Omega;&ndash;&hellip;&euro;&bull;&dagger;&permil;&hearts;&frac12;')).toBe('éÉüß«»→←↔⇔αΩ–…€•†‰♥½');
  });

  it('a name is case sensitive', () => {
    expect(decodeEntities('&EACUTE; &Eacute;')).toBe('&EACUTE; É');
  });

  it('a name that the object prototype has stays as written', () => {
    expect(decodeEntities('&constructor; &toString; &__proto__; &hasOwnProperty; &valueOf;')).toBe('&constructor; &toString; &__proto__; &hasOwnProperty; &valueOf;');
  });

  it('numbers decode in decimal and hexadecimal', () => {
    expect(decodeEntities('&#233; &#xE9; &#XE9; &#128512;')).toBe('é é é 😀');
  });

  it('a number that is not a Unicode scalar value stays as written', () => {
    for (const reference of ['&#0;', '&#xD800;', '&#55357;', '&#xDFFF;', '&#1114112;', '&#x110000;']) expect(decodeEntities(reference)).toBe(reference);
  });

  it('a reference with no end stays as written', () => {
    expect(decodeEntities('&eacute &#233 &')).toBe('&eacute &#233 &');
  });

  it('a body decodes them', () => {
    expect(htmlText('<p>caf&eacute; &laquo;x&raquo; &rarr; y</p>')).toBe('café «x» → y');
  });
});
