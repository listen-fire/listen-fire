// What a message WHERE becomes in Gmail's search syntax. 0.17 tests a list
// field by membership (`List.includes(m.Labels, "INBOX")`) where 0.16 wrote
// `m.Labels == "INBOX"`, and an older core sends `"INBOX" IN m.Labels`; each
// reaches Gmail as one query, not a read of the whole mailbox.

import type { Expression } from 'engine-contracts/expression/expression';

import { appliesWhereExactly, gmailQueryFromWhere } from '../filter';
import { describeGmailType } from '../schema';
import { GMAIL_MESSAGE_TYPE_ID } from '../types';

const field = (name: string): Expression => ({ type: 'edge_property', propertyTypeId: name });
const text = (value: string): Expression => ({ type: 'static', value });
const compare = (op: 'eq' | 'in' | 'contains', left: Expression, right: Expression): Expression => ({ type: 'compare', op, left, right });

describe('gmailQueryFromWhere over a list field', () => {
  it('sends the value-on-the-left wire form `"INBOX" IN m.Labels` (older cores) as it sends `m.Labels == "INBOX"`', () => {
    const written = gmailQueryFromWhere(compare('eq', field('Labels'), text('INBOX')));
    expect(written).toBe('label:INBOX');
    expect(gmailQueryFromWhere(compare('in', text('INBOX'), field('Labels')))).toBe(written);
  });

  it('still sends a field IN a list of literals as any of them', () => {
    const list: Expression = { type: 'list', elements: [text('INBOX'), text('IMPORTANT')] };
    expect(gmailQueryFromWhere(compare('in', field('Labels'), list))).toBe('{label:INBOX label:IMPORTANT}');
  });
});

// Gmail's `to:` and `cc:` find a message by one of its recipients: the
// meaning of membership (`List.includes(m.To, "rita@acme.com")`, which an
// older core sends value on the left). Any other op on the list is the
// engine's alone, and so is a recipient Gmail's term cannot spell.
describe('gmailQueryFromWhere over To and Cc', () => {
  for (const [name, operator] of [['To', 'to'], ['Cc', 'cc']] as const) {
    it(`pushes membership of an address in ${name}, in either form, as ${operator}:`, () => {
      expect(gmailQueryFromWhere(compare('contains', field(name), text('rita@acme.com')))).toBe(`${operator}:rita@acme.com`);
      expect(gmailQueryFromWhere(compare('in', text('rita@acme.com'), field(name)))).toBe(`${operator}:rita@acme.com`);
    });

    it(`pushes a recipient written with its name in ${name} by its address`, () => {
      expect(gmailQueryFromWhere(compare('contains', field(name), text('"Rita Okoye" <rita@acme.com>')))).toBe(`${operator}:rita@acme.com`);
    });

    it(`leaves == and a field IN a list on ${name} to the engine`, () => {
      expect(gmailQueryFromWhere(compare('eq', field(name), text('rita@acme.com')))).toBeUndefined();
      const list: Expression = { type: 'list', elements: [text('rita@acme.com'), text('anil@acme.com')] };
      expect(gmailQueryFromWhere(compare('in', field(name), list))).toBeUndefined();
    });

    it(`leaves a ${name} value Gmail's term cannot spell to the engine`, () => {
      expect(gmailQueryFromWhere(compare('contains', field(name), text('Rita Okoye')))).toBeUndefined();
    });

    it(`declares only contains on ${name}`, () => {
      const message = describeGmailType(GMAIL_MESSAGE_TYPE_ID);
      expect(message?.fields.find((f) => f.displayName === name)?.capability?.filterOperators).toEqual(['contains']);
    });
  }
});

describe('the To and Cc descriptions', () => {
  it('say an entry is the whole header entry, matched exactly', () => {
    const message = describeGmailType(GMAIL_MESSAGE_TYPE_ID);
    for (const id of ['to', 'cc']) {
      const description = message?.fields.find((f) => f.fieldId === id)?.description ?? '';
      expect(description).toContain('whole');
      expect(description).toContain('exactly');
    }
  });
});

// The address fields hold the bare lower case address, so the search is by it.
describe('gmailQueryFromWhere over the address fields', () => {
  it('pushes From Address == as from:, lower cased', () => {
    expect(gmailQueryFromWhere(compare('eq', field('From Address'), text('Rita@Acme.com')))).toBe('from:rita@acme.com');
  });

  for (const [name, operator] of [['To Addresses', 'to'], ['Cc Addresses', 'cc']] as const) {
    it(`pushes membership in ${name} as ${operator}:, lower cased, in either form`, () => {
      expect(gmailQueryFromWhere(compare('contains', field(name), text('AL@y.com')))).toBe(`${operator}:al@y.com`);
      expect(gmailQueryFromWhere(compare('in', text('AL@y.com'), field(name)))).toBe(`${operator}:al@y.com`);
    });
  }

  it('leaves another op, or a value that is not one bare address, to the engine', () => {
    expect(gmailQueryFromWhere(compare('contains', field('From Address'), text('acme.com')))).toBeUndefined();
    expect(gmailQueryFromWhere(compare('eq', field('To Addresses'), text('a@x.com')))).toBeUndefined();
    expect(gmailQueryFromWhere(compare('contains', field('To Addresses'), text('Rita Okoye')))).toBeUndefined();
  });

  it('declares eq on From Address and contains on the two lists, all read only, and says lower case', () => {
    const message = describeGmailType(GMAIL_MESSAGE_TYPE_ID);
    const by = (name: string) => message?.fields.find((f) => f.displayName === name);
    expect(by('From Address')).toMatchObject({ writable: false, kind: 'string', capability: { filterOperators: ['eq'] } });
    for (const name of ['To Addresses', 'Cc Addresses']) {
      expect(by(name)).toMatchObject({ writable: false, kind: 'string', cardinality: 'many', capability: { filterOperators: ['contains'] } });
    }
    for (const name of ['From Address', 'To Addresses', 'Cc Addresses']) expect(by(name)?.description).toContain('lower case');
    for (const name of ['From', 'To', 'Cc']) expect(by(name)?.description).toContain(`${name} Address`);
  });
});

// Gmail's word search answers wider than `==`, `IN` and a membership, but for
// an order (`m.Subject > "M"`) it would answer only the messages holding the
// word M: narrower than the engine's own test. Such a comparison is not sent,
// and the search does not stop at a LIMIT.
describe('gmailQueryFromWhere over an order on a text field', () => {
  const ordered = (op: 'gt' | 'gte' | 'lt' | 'lte', name: string, value: string): Expression => ({ type: 'compare', op, left: field(name), right: text(value) });

  for (const name of ['Subject', 'From', 'Labels']) {
    for (const op of ['gt', 'gte', 'lt', 'lte'] as const) {
      it(`leaves ${name} ${op} to the engine, and takes no LIMIT`, () => {
        expect(gmailQueryFromWhere(ordered(op, name, 'M'))).toBeUndefined();
        expect(appliesWhereExactly(ordered(op, name, 'M'))).toBe(false);
      });
    }
  }

  it('sends the rest of an AND that holds one', () => {
    const where: Expression = { type: 'logical', op: 'and', operands: [ordered('gt', 'Subject', 'M'), compare('contains', field('Labels'), text('Deals'))] };
    expect(gmailQueryFromWhere(where)).toBe('label:Deals');
    expect(appliesWhereExactly(where)).toBe(false);
  });
});
