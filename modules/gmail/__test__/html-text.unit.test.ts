// The text a message that has only HTML gets. A component cannot load the
// `html-to-text` package (its dependency resolves to a source file that needs
// a module a bundle does not have), so `html_text.ts` converts the HTML the
// module reads in mail: this pins it to that package's output, which it
// replaced. The package stays a test dependency for this comparison.

import { convert } from 'html-to-text';

import { htmlText } from '../html_text';

const SAME_AS_THE_PACKAGE: Record<string, string> = {
  'a paragraph with an inline element': '<p>The figures are <b>attached</b>.</p>',
  'line breaks': 'a<br>b<br/>c',
  'two breaks and a signature': 'Hi,<br><br>Thanks<br>Ann',
  'headings are upper case with room above': '<h1>Title</h1><p>body</p><h3>sub</h3>',
  'a heading after a paragraph': '<p>a</p><h1>s</h1>',
  'a link is followed by where it goes': '<a href="https://x.example/a">link</a> and <a href="mailto:a@b.c">a@b.c</a>',
  'a link to its own text': '<a href="https://same.example">https://same.example</a>',
  'a link to a place in the page is just its text': '<a href="#top">top</a>',
  'a link with no href': '<a>plain</a>',
  'an unordered list': '<ul><li>one</li><li>two <b>b</b></li></ul>',
  'an ordered list': '<ol><li>one</li><li>two</li></ol>',
  'a list between paragraphs': '<p>a</p><ul><li>x</li></ul><p>b</p>',
  'a list after text': 'a<ul><li>x</li></ul>b',
  'a paragraph in a list item': '<ul><li><p>x</p></li></ul>',
  'divs are lines': '<div>one</div><div>two</div>',
  'nested divs': '<div><div>a</div></div>',
  'a div around text and a div': '<div>a<div>b</div>c</div>',
  'a paragraph beside a div': '<p>a</p><div>b</div>',
  'paragraphs': '<p>one</p><p>two</p>',
  'a break before a paragraph ends': '<p>a<br></p><p>b</p>',
  'entities': '&amp; &lt;b&gt; &nbsp;x &#233; &#x2014; &quot;q&quot; &copy;',
  'a style element': '<style>p{color:red}</style><p>x</p>',
  'a script element': '<script>var a=1</script>t',
  'a whole page': '<html><head><title>T</title></head><body><p>x</p></body></html>',
  'a long paragraph is wrapped at 80 columns': `<p>${'word '.repeat(40)}</p>`,
  'a long list item is wrapped under its text': `<ul><li>${'word '.repeat(40)}</li></ul>`,
  'white space is collapsed': '<p>  lots   of\n space </p>',
  'a quotation': '<blockquote>quoted</blockquote>after',
  'a quotation after a paragraph': '<p>a</p><blockquote>q</blockquote>',
  'a rule': '<p>a</p><hr><p>b</p>',
  'an image': '<img src="x.png" alt="logo">',
  'no markup at all': 'plain text only',
  'preformatted text': '<pre>  x\n y</pre>',
  'a comment': 'a<!-- hidden -->b',
  'upper case tags': '<P>a</P><BR>b',
  'a tag that never closes': '<p>a<b>bold',
};

describe('the text of an HTML body', () => {
  for (const [name, html] of Object.entries(SAME_AS_THE_PACKAGE)) {
    it(`${name}: what html-to-text made`, () => {
      expect(htmlText(html)).toBe(convert(html));
    });
  }

  it('nothing, for nothing', () => {
    expect(htmlText('')).toBe('');
  });
});
