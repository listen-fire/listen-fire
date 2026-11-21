// A host reads each walk a function makes from a connection off the check
// answer (`functionWalksOf`), each hop as a listen plan's, and tells with
// `isPurePredicate` whether the engine hands its WHERE to the module: the
// game's lookups, found by the checker and not by scanning the source.

import { isPurePredicate } from 'movement-lang';

import type { CatalogSnapshot } from 'movement-lang';

import { checkAnswerInRust, functionWalksOf } from '../../../public/movement-engine';

// Read as a host reads a snapshot it was sent.
const CATALOG: CatalogSnapshot = JSON.parse(
  JSON.stringify({
    adapters: {
      world: {
        canFire: false,
        constructionArgs: [],
        schemas: {
          '': {
            positions: { Thing: { properties: { Name: 'text', Tags: { kind: 'list', of: 'text' } }, edges: {} } },
            collections: { Things: { target: 'Thing' } },
            writableRoots: {},
          },
        },
      },
    },
    credentials: {},
    plugins: {},
  }),
);

const SOURCE = [
  'import { world } from adapters',
  'dungeon = connect world',
  'function bears() {',
  '  she = only(dungeon-[b:Things WHERE List.includes(b.Tags, "she-bear")]->)',
  '  if (exists(dungeon-[t:Things WHERE Text.lower(t.Name) == "bear"]->)) {',
  '    return "dungeon-[:Things WHERE Name == \'x\']->"',
  '  }',
  '  return she?.Name',
  '}',
  '',
].join('\n');

describe('functionWalksOf', () => {
  it("reads each function's walks from a connection off the check answer, and none written in text", () => {
    const walks = functionWalksOf(checkAnswerInRust({ source: SOURCE, catalog: CATALOG }));
    expect(walks.map((walk) => [walk.movement, walk.connection, walk.adapter, walk.hops.map((hop) => `${hop.alias ?? ''}:${hop.edge}->${hop.to ?? '?'}`)])).toEqual([
      ['bears', 'dungeon', 'world', ['b:Things->Thing']],
      ['bears', 'dungeon', 'world', ['t:Things->Thing']],
    ]);
    // The tag test is sent to the module; the lowered name is checked by the engine on what comes back.
    expect(walks.map((walk) => walk.hops[0].filter !== undefined && isPurePredicate(walk.hops[0].filter))).toEqual([true, false]);
  });

  it('reads none from an answer that lists none', () => {
    expect(functionWalksOf({ diagnostics: [], stamps: [] })).toEqual([]);
  });
});
