// A host reads a record's stamp as listen-fire's tool does: the type keyed by
// it, else the one type that shows it as its name. A module released before
// types were keyed by the module's own id stamps its records with the name
// its type shows, and a program listens for that type by the same name.

import type { Arrival, ListenPlan } from 'engine-contracts';
import type { InstanceSchema } from 'movement-lang';

import { arrivalAsRead, listenFires, readStamp, type PlannedListen } from '../listen_plans';

const schema: InstanceSchema = {
  positions: {
    'email:message': { properties: { Subject: 'text', Labels: { kind: 'list', of: 'text' } }, edges: {}, fieldIds: { Subject: 'subject' }, displayName: 'Email' },
    'email:thread': { properties: { Topic: 'text' }, edges: {}, fieldIds: { Topic: 'topic' }, displayName: 'Thread' },
    // A name two types show, and a key that is also the name another shows.
    'a:deal': { properties: {}, edges: {}, displayName: 'Deal' },
    'b:deal': { properties: {}, edges: {}, displayName: 'Deal' },
    Thread: { properties: {}, edges: {}, displayName: 'Chain' },
  },
  collections: {},
  writableRoots: {},
};

const plan: ListenPlan = {
  movement: 'reply',
  connection: 'mail',
  adapter: 'email',
  hops: [
    {
      edge: 'Emails',
      from: '',
      to: 'email:message',
      alias: 'm',
      checked: { type: 'compare', op: 'eq', left: { type: 'edge_property', propertyTypeId: 'Subject', fieldOnly: true }, right: { type: 'static', value: 'hello' } },
      judged: 'arrival',
    },
  ],
};
const listen: PlannedListen = { plan, pipeline: 'listen:email:reply:00000000' };
const delivered = { adapterType: 'email' };

function arrivalStamped(stamp: string | undefined): Exclude<Arrival, { gone: true }> {
  return { edge: 'Emails', identity: 'm1', landing: { recordId: 'm1', ...(stamp !== undefined ? { recordType: stamp } : {}), fields: { subject: 'hello' } } };
}

// The host's reading of an arrival, as the embedding host does it.
function heard(arrival: Exclude<Arrival, { gone: true }>) {
  const read = arrivalAsRead(plan, arrival, schema);
  if ('undecided' in read) throw new Error(read.undecided);
  return read.read;
}

function judged(arrival: Exclude<Arrival, { gone: true }>) {
  return listenFires(listen, arrival, { ...delivered, schema }, 0);
}

describe("a listen on a type whose id is not its name, judged from a record's stamp", () => {
  it('fires on an arrival stamped with the id', () => {
    expect(judged(arrivalStamped('email:message'))).toEqual({ fires: true });
  });

  it('fires on an arrival stamped with the name the type shows, its fields named and filled as for the id', () => {
    const arrival = arrivalStamped('Email');
    expect(judged(arrival)).toEqual({ fires: true });
    expect(heard(arrival).landing.fields).toEqual(heard(arrivalStamped('email:message')).landing.fields);
    expect(heard(arrival).landing.fields).toEqual({ subject: 'hello', Subject: 'hello', Labels: [] });
  });

  it('reads a stamp that is a key as that key, though another type shows it as its name', () => {
    expect(heard({ ...arrivalStamped('Thread'), landing: { recordType: 'Thread', fields: { topic: 'x' } } }).landing.fields).toEqual({ topic: 'x' });
  });

  it('reads a stamp that is neither a key nor a shown name as written, and skips it by its type', () => {
    expect(judged(arrivalStamped('Memo'))).toEqual({ skips: 0, reason: expect.stringContaining('Memo') });
  });

  it('reads an arrival that states no type as it came', () => {
    expect(heard(arrivalStamped(undefined)).landing.fields).toEqual({ subject: 'hello' });
  });

  it('reads a stamp as the engine does: a key first, else the one type that shows it, else as written', () => {
    expect(readStamp(schema, 'email:message')).toEqual({ key: 'email:message' });
    expect(readStamp(schema, 'Email')).toEqual({ key: 'email:message' });
    expect(readStamp(schema, 'Thread')).toEqual({ key: 'Thread' });
    expect(readStamp(schema, 'Memo')).toEqual({ key: 'Memo' });
    expect(readStamp(undefined, 'Email')).toEqual({ key: 'Email' });
    expect(readStamp(schema, 'Deal')).toEqual({ ambiguous: expect.stringContaining("'a:deal' and 'b:deal'") });
  });

  it('reads a carried record by its stamp only where the plan has an earlier hop to carry it', () => {
    const carried = { ...arrivalStamped('Email'), parents: [{ recordType: 'Deal', fields: {} }, { recordType: 'Email', fields: { subject: 'x' } }] };
    expect(arrivalAsRead(plan, carried, schema)).toEqual({ read: expect.objectContaining({ parents: carried.parents }) });
    const twoHops: ListenPlan = { ...plan, hops: [{ edge: 'Threads', from: '', to: 'email:thread', judged: 'arrival' }, ...plan.hops] };
    expect(arrivalAsRead(twoHops, carried, schema)).toEqual({ undecided: expect.stringContaining("a record's type is 'Deal'") });
  });

  it('leaves a judgement of a stamp two types show undecided, with the engine\'s message, rather than reading it as either', () => {
    expect(judged(arrivalStamped('Deal'))).toEqual({
      undecided: expect.stringContaining("a record's type is 'Deal', the name of 2 types its connection holds ('a:deal' and 'b:deal')"),
    });
  });
});
