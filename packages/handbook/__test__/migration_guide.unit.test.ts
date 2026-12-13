// The 0.13 migration guide's programs are checked as the README's are: each
// whole program it shows (a fence that opens with its imports) checks clean
// under this release against the captured schemas of the real modules. The
// fragments that show a retired form are not programs, and are not checked.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { LANGUAGE_VERSION, checkSourceInRust } from 'movement-lang';
import { HANDBOOK_CATALOG } from '../testing';

const whole = readFileSync(join(__dirname, '..', '..', '..', 'docs', 'language', 'migrating-to-0.13.md'), 'utf8');
// Section 8's listens are checked by `listen-fire check` against the real
// modules they name (apps/cli's upgrade test), most of which this catalog lacks.
const listens = whole.indexOf('## 8. Listens are traversals');
const guide = whole.slice(0, listens) + whole.slice(whole.indexOf('## 9. ', listens));
// A program is a fenced block that connects a system. The one that connects
// `@lf/forms` shows how 0.13 did it: that module was removed in 0.18, so it is
// history and not a program of this release.
const programs = [...guide.matchAll(/^```\n([\s\S]*?)^```$/gm)]
  .map((m) => m[1])
  .filter((block) => /^\w+ *= connect /m.test(block) && !block.includes('@lf/forms'));

describe('the programs the 0.13 migration guide shows', () => {
  it('show a replacement for each retired form', () => {
    expect(programs.length).toBeGreaterThanOrEqual(2);
  });

  it.each(programs.map((source, i) => [i + 1, source]))('program %i checks clean under this release', (_i, source) => {
    const errors = checkSourceInRust(source, HANDBOOK_CATALOG, { languageVersion: LANGUAGE_VERSION })
      .filter((d) => (d.severity ?? 'error') === 'error')
      .map((d) => `${d.code}: ${d.message}`);
    expect(errors).toEqual([]);
  });
});

// The 0.14 guide's whole programs are held to the same rule. Its before/after
// tables are fragments, and a fragment is never a program.
const guide14 = readFileSync(join(__dirname, '..', '..', '..', 'docs', 'language', 'migrating-to-0.14.md'), 'utf8');
const programs14 = [...guide14.matchAll(/^```\n([\s\S]*?)^```$/gm)].map((m) => m[1]).filter((block) => /^\w+ *= connect /m.test(block));

describe('the programs the 0.14 migration guide shows', () => {
  it('show at least one whole program', () => {
    expect(programs14.length).toBeGreaterThanOrEqual(1);
  });

  it.each(programs14.map((source, i) => [i + 1, source]))('program %i checks clean under this release', (_i, source) => {
    const errors = checkSourceInRust(source, HANDBOOK_CATALOG, { languageVersion: LANGUAGE_VERSION })
      .filter((d) => (d.severity ?? 'error') === 'error')
      .map((d) => `${d.code}: ${d.message}`);
    expect(errors).toEqual([]);
  });
});

// The 0.15 guide's whole program is held to the same rule.
const guide15 = readFileSync(join(__dirname, '..', '..', '..', 'docs', 'language', 'migrating-to-0.15.md'), 'utf8');
const programs15 = [...guide15.matchAll(/^```\n([\s\S]*?)^```$/gm)].map((m) => m[1]).filter((block) => /^\w+ *= connect /m.test(block));

describe('the programs the 0.15 migration guide shows', () => {
  it('show at least one whole program', () => {
    expect(programs15.length).toBeGreaterThanOrEqual(1);
  });

  // The guide is history: it shows the 0.15 spelling of a sort, which 0.17
  // retires (docs/language/migrating-to-0.17.md, section 3). Under this
  // release each program draws that refusal and no other.
  const RETIRED_IN_0_17 = ['MOV_V5_SPELLING: the retired spelling `sort` of a list of text is written `Text.sort`'];

  it.each(programs15.map((source, i) => [i + 1, source]))('program %i checks clean under this release, but for the sort 0.17 renamed', (_i, source) => {
    const errors = checkSourceInRust(source, HANDBOOK_CATALOG, { languageVersion: LANGUAGE_VERSION })
      .filter((d) => (d.severity ?? 'error') === 'error')
      .map((d) => `${d.code}: ${d.message}`);
    expect(errors).toEqual(RETIRED_IN_0_17);
  });
});

// The 0.16 guide's whole program is held to the same rule.
const guide16 = readFileSync(join(__dirname, '..', '..', '..', 'docs', 'language', 'migrating-to-0.16.md'), 'utf8');
const programs16 = [...guide16.matchAll(/^```\n([\s\S]*?)^```$/gm)].map((m) => m[1]).filter((block) => /^\w+ *= connect /m.test(block));

describe('the programs the 0.16 migration guide shows', () => {
  it('show at least one whole program', () => {
    expect(programs16.length).toBeGreaterThanOrEqual(1);
  });

  it.each(programs16.map((source, i) => [i + 1, source]))('program %i checks clean under this release', (_i, source) => {
    const errors = checkSourceInRust(source, HANDBOOK_CATALOG, { languageVersion: LANGUAGE_VERSION })
      .filter((d) => (d.severity ?? 'error') === 'error')
      .map((d) => `${d.code}: ${d.message}`);
    expect(errors).toEqual([]);
  });
});

// The 0.17 guide's whole program is held to the same rule. Its before/after
// tables are fragments, and a fragment is never a program.
const guide17 = readFileSync(join(__dirname, '..', '..', '..', 'docs', 'language', 'migrating-to-0.17.md'), 'utf8');
const programs17 = [...guide17.matchAll(/^```\n([\s\S]*?)^```$/gm)].map((m) => m[1]).filter((block) => /^\w+ *= connect /m.test(block));

describe('the programs the 0.17 migration guide shows', () => {
  it('show at least one whole program', () => {
    expect(programs17.length).toBeGreaterThanOrEqual(1);
  });

  it.each(programs17.map((source, i) => [i + 1, source]))('program %i checks clean under this release', (_i, source) => {
    const errors = checkSourceInRust(source, HANDBOOK_CATALOG, { languageVersion: LANGUAGE_VERSION })
      .filter((d) => (d.severity ?? 'error') === 'error')
      .map((d) => `${d.code}: ${d.message}`);
    expect(errors).toEqual([]);
  });
});
