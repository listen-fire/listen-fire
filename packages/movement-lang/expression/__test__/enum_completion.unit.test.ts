// A completion for a text choice inserts it the way a string literal reads
// back to the choice: the backslash escaped as well as the quote.

import { getCompletions } from '../formula';

describe('a completion of a choice that holds a quote or a backslash', () => {
  const choices = ['6" nails', 'back\\slash'];

  it('inside a string is escaped so the literal reads back to the choice', () => {
    const inserted = getCompletions('"', 1, [], undefined, undefined, undefined, choices).map(c => c.insert);
    expect(inserted).toEqual(['6\\" nails"', 'back\\\\slash"']);
  });

  it('outside a string is a whole literal that reads back to the choice', () => {
    const inserted = getCompletions('', 0, [], undefined, undefined, undefined, choices)
      .filter(c => c.kind === 'option')
      .map(c => c.insert);
    expect(inserted).toEqual(['"6\\" nails"', '"back\\\\slash"']);
  });

  it('after a comparison on a single quoted string escapes the single quote and the backslash', () => {
    const properties = [{ name: 'Stage', enumValues: ["it's", 'back\\slash'] }] as unknown as Parameters<typeof getCompletions>[2];
    const inserted = getCompletions('Stage == ', 9, properties)
      .filter(c => c.kind === 'option')
      .map(c => c.insert);
    expect(inserted).toEqual(["'it\\'s'", "'back\\\\slash'"]);
  });

  it('inside a double quoted string escapes an interpolation opener, and in a single quoted one leaves it', () => {
    const interpolating = ['cost ${x}'];
    expect(getCompletions('"', 1, [], undefined, undefined, undefined, interpolating).map(c => c.insert)).toEqual(['cost \\${x}"']);
    expect(getCompletions("'", 1, [], undefined, undefined, undefined, interpolating).map(c => c.insert)).toEqual(["cost ${x}'"]);
  });
});
