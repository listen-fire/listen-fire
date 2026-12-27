// The handbook's front page: short enough to read on every build and held to
// the prose contract. Its examples are checked with the chapters'
// (engine_claims.unit.test.ts takes `frontPageClaims()` alongside them); the
// anchors diagnostics name are held by pointers.unit.test.ts.

import { LANGUAGE_VERSION, checkSourceInRust } from 'movement-lang';
import { reference as referenceChapter } from '../chapters/reference';
import { CONCEPTS, TS_EXCEPT, exampleProgram, frontPageClaims, frontSection, renderFrontPage } from '../front_page';
import { proseViolations } from '../prose_rules';
import { HANDBOOK_CATALOG } from '../testing';

/** The page is read on every build; past this it stops being a front page.
 *  810, not 800: the build loop's pointer at the micro example lookup.
 *  860: the page lists every statement and expression word that cannot be a
 *  name, and shows how a value is chosen outside a walk's brackets. */
const WORD_CEILING = 860;

const words = (text: string) => text.split(/\s+/).filter(Boolean).length;

describe('the front page', () => {
  const page = renderFrontPage();

  it(`stays under ${WORD_CEILING} words`, () => {
    expect(words(page)).toBeLessThanOrEqual(WORD_CEILING);
  });

  it('holds the prose contract — it may name the tools of the build loop, and nothing else is relaxed', () => {
    const asChapter = { id: 'foundations' as const, title: 'Front page', content: page };
    expect(proseViolations(asChapter, { agentFacing: true })).toEqual([]);
  });

  it('only shows examples that are checked', () => {
    const shown = [...TS_EXCEPT, ...CONCEPTS].filter((e) => e.example !== undefined).length;
    expect(frontPageClaims()).toHaveLength(shown);
    // A whole-file example is shown exactly as checked; every other one is
    // checked inside the prelude the page leaves unsaid.
    for (const entry of [...TS_EXCEPT, ...CONCEPTS]) {
      if (entry.example === undefined) continue;
      const probe = exampleProgram(entry.example);
      if ('file' in entry.example) expect(page).toContain(probe.trimEnd());
      else expect(page).not.toContain(probe);
    }
  });

  // The words the handbook says are never names are the ones the parser and
  // checker refuse as names, and each refusal lists the same words.
  it('lists as never names the words a binding is refused, `all` among them', () => {
    const listed = (text: string) => [...text.matchAll(/`([A-Za-z]+)`/g)].map((m) => m[1]);
    const reference = /A name you coin is never a word of the language.*They are (.*)\.\n/.exec(referenceChapter.content)?.[1];
    expect(reference).toBeDefined();
    const words = listed(reference ?? '');
    expect(words).toContain('all');
    const refusal = (word: string) => {
      const source = `function f(t: <text>) {\n  ${word} = 1\n}\n`;
      try {
        return checkSourceInRust(source, HANDBOOK_CATALOG, { languageVersion: LANGUAGE_VERSION }).map((d) => d.message).find((m) => m.includes("can't be a name"));
      } catch (error) {
        return error instanceof Error ? error.message : String(error);
      }
    };
    for (const word of words) {
      const said = refusal(word) ?? `'${word}' was bound`;
      expect(said).toContain(`'${word}' `);
      expect(said).toContain(`Words that can't be names: ${words.join(', ')}`);
    }
    const front = frontSection('statements');
    expect(front.ok).toBe(true);
    if (front.ok) for (const word of listed(/Never names: (.*)\./.exec(front.content)?.[1] ?? '')) expect(words).toContain(word);
  });

  // The front page names the words that start a statement and the words an
  // expression reads as themselves, and sums up the rest as core words and
  // namespaces; a word the parser refuses for either of the first two is on it.
  it('lists on the front page every statement word and expression word a binding is refused', () => {
    const listed = (text: string) => [...text.matchAll(/`([A-Za-z]+)`/g)].map((m) => m[1]);
    const reference = /A name you coin is never a word of the language.*They are (.*)\.\n/.exec(referenceChapter.content)?.[1] ?? '';
    const front = frontSection('statements');
    expect(front.ok).toBe(true);
    const onFront = front.ok ? listed(/Never names: (.*)\./.exec(front.content)?.[1] ?? '') : [];
    const missing = listed(reference).filter((word) => {
      const source = `function f(t: <text>) {\n  ${word} = 1\n}\n`;
      let said: string;
      try {
        said = checkSourceInRust(source, HANDBOOK_CATALOG, { languageVersion: LANGUAGE_VERSION }).map((d) => d.message).find((m) => m.includes("can't be a name")) ?? '';
      } catch (error) {
        said = error instanceof Error ? error.message : String(error);
      }
      return /starts a statement|expression word/.test(said) && !onFront.includes(word);
    });
    expect(missing).toEqual([]);
  });

  it('carries every concept with no TypeScript analogue', () => {
    expect(CONCEPTS.map((c) => c.anchor)).toEqual(['systems', 'graph-and-paths', 'identity', 'extraction', 'runs']);
  });

  it('answers each anchor alone, and names the real ones for an unknown one', () => {
    for (const entry of [...TS_EXCEPT, ...CONCEPTS]) {
      const section = frontSection(entry.anchor);
      expect(section.ok).toBe(true);
      if (section.ok) expect(section.content).toContain(entry.title);
    }
    const missing = frontSection('nope');
    expect(missing.ok).toBe(false);
    if (!missing.ok) expect(missing.error).toContain('maybe-absent');
  });
});
