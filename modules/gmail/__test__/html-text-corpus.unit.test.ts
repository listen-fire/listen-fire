// Inputs that mail clients produce, with the text `html-to-text` 9.0.5 made for
// each (recorded once into `fixtures/html-text-corpus.json`; the package is not
// run here). The converter matches every one except the listed differences,
// where the test pins the converter's own text so a change shows.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { htmlText } from '../html_text';

interface Recorded {
  name: string;
  html: string;
  text: string;
}

const corpus: Recorded[] = JSON.parse(readFileSync(join(__dirname, 'fixtures', 'html-text-corpus.json'), 'utf8'));

// The package decodes the 2,231 names of HTML 5, a name with no semicolon, and
// turns a number that is no character into U+FFFD; this reads the 252 names of
// HTML 4 with their semicolon and leaves any other reference as written.
const DIFFERENT: Record<string, string> = {
  'a html5 only name': '&check; &amp ♥',
  'numbers that are not characters': '&#0; &#xD800; &#x110000; A',
};

describe('the text of mail HTML, against what html-to-text recorded', () => {
  for (const { name, html, text } of corpus) {
    const own = DIFFERENT[name];
    if (own === undefined) {
      it(`${name}: as the package made it`, () => {
        expect(htmlText(html)).toBe(text);
      });
    } else {
      it(`${name}: differs from the package, pinned`, () => {
        expect(htmlText(html)).toBe(own);
        expect(own).not.toBe(text);
      });
    }
  }
});
