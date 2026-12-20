// A message with only an HTML body gets its `Body` from the module's own HTML to text conversion (`html_text.ts`, the
// one `@lf/gmail` uses): a component cannot load the `html-to-text` package. A plain part wins when there is one.

import { normalisedBody } from '../adapter';

describe('the Body of a message', () => {
  it('is the text of its HTML when it has no plain part, laid out in blocks', () => {
    expect(normalisedBody({ bodyHtml: '<p>Hello <b>Ada</b>,</p><p>See <a href="https://example.com/x">the deck</a>.</p>' })).toBe(
      'Hello Ada,\n\nSee the deck [https://example.com/x].',
    );
  });

  it('is the plain part when there is one', () => {
    expect(normalisedBody({ bodyText: 'Plain words', bodyHtml: '<p>Html words</p>' })).toBe('Plain words');
  });
});
