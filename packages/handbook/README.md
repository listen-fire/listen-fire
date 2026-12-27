# @listen-fire/handbook

The authoring handbook for the listen-fire language. It is data, plus functions that return its text. The authoring MCP server serves the same chapters.

## Read it

The chapters are not files in the package. You read them through functions. A chapter is split into sections, and a section is the usual unit to read: an author who needs one rule is handed one rule.

```js
import { renderCoreIndex, getCoreChapter, CORE_CHAPTERS } from '@listen-fire/handbook';

// The index: what to read for each situation, then every chapter.
console.log(renderCoreIndex());

// Every chapter id.
console.log(Object.keys(CORE_CHAPTERS));

// One whole chapter.
const chapter = getCoreChapter('writes');
if (chapter.ok) console.log(chapter.content);
else console.error(chapter.error);

// One section of a chapter.
const section = getCoreChapter('writes', 'identity');
if (section.ok) console.log(section.content);
else console.error(section.error);
```

`getCoreChapter` returns `{ ok: true, content }` or `{ ok: false, error }`. The error names the chapters or sections that exist.

## Other exports

- `renderFrontPage()` returns the front page, a short tour of the language. `frontSection(anchor)` returns one entry of it.
- `searchLanguage({ query }, CORE_CHAPTERS)` searches the book for a function, a concept or a recipe.
- `searchExamples(query)` returns the short examples that best match a question.
- `getMovementDoctrine()` returns the foundations chapter as one block, for an authoring agent's system prompt.
- `readChapter` and `renderIndex` do what the `getCore` functions do over a book you assemble yourself, for example with the sections of your own systems added.
- `@listen-fire/handbook/testing` holds the catalog every shown example is checked against, for the tests of a host that adds its own sections.

## Versions

The package needs `@listen-fire/engine`, `@listen-fire/engine-contracts` and `@listen-fire/movement-lang`, each at `>=0.18.3 <1.0.0`. `npm install @listen-fire/handbook` installs them with it.
