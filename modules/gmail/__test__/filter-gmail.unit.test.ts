// What a message WHERE becomes in Gmail's search syntax. 0.17 tests a list
// field by membership (`"INBOX" IN m.Labels`) where 0.16 wrote `m.Labels ==
// "INBOX"`; both reach Gmail as one query, not a read of the whole mailbox.

import type { Expression } from 'engine-contracts/expression/expression';

import { gmailQueryFromWhere } from '../filter';

const field = (name: string): Expression => ({ type: 'edge_property', propertyTypeId: name });
const text = (value: string): Expression => ({ type: 'static', value });
const compare = (op: 'eq' | 'in' | 'contains', left: Expression, right: Expression): Expression => ({ type: 'compare', op, left, right });

describe('gmailQueryFromWhere over a list field', () => {
  it('sends `"INBOX" IN m.Labels` as it sends `m.Labels == "INBOX"`', () => {
    const written = gmailQueryFromWhere(compare('eq', field('Labels'), text('INBOX')));
    expect(written).toBe('label:INBOX');
    expect(gmailQueryFromWhere(compare('in', text('INBOX'), field('Labels')))).toBe(written);
  });

  it('still sends a field IN a list of literals as any of them', () => {
    const list: Expression = { type: 'list', elements: [text('INBOX'), text('IMPORTANT')] };
    expect(gmailQueryFromWhere(compare('in', field('Labels'), list))).toBe('{label:INBOX label:IMPORTANT}');
  });
});
