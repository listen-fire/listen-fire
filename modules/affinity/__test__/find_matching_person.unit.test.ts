// `findMatchingPerson` is a person write's identity search. The module's rules
// decide: an email the person holds, then the exact full name. Nothing else
// finds a record, and the write creates. Email matching decides create-vs-reconcile, and
// Affinity adjudicates the same question with a constraint of its own — so
// every case where our answer is narrower than Affinity's is either a hard 422
// (create) or a polluted contact (a case-variant email grafted onto a record
// that already had it).
//
// Verified against fake-channels over HTTP: an email differing only in case
// misses here, falls through to the name search, and — when the name has also
// drifted — reaches a create that Affinity rejects.

import type { AffinityAPIClient } from '../api_client';

import { AffinityOperations } from '../operations';
import { normalizeEmail, ownsEmail } from '../common';
import { checkCustomFieldValues } from '../shared';
import { valueType } from '../api_client';

const STORED = 'b.smith@acme.example';

type Person = { id: number; first_name: string; last_name: string; primary_email: string | null; emails: string[]; organization_ids?: number[] };

function operationsWith(people: Person[]) {
  const findManyPeople = jest.fn(async ({ search }: { search: string }) => {
    const term = search.toLowerCase();
    return people.filter(
      (p) =>
        p.primary_email?.toLowerCase().includes(term) ||
        p.emails.some((e) => e.toLowerCase().includes(term)) ||
        `${p.first_name} ${p.last_name}`.toLowerCase().includes(term),
    );
  });

  const client = { findManyPeople } as unknown as AffinityAPIClient;
  return { operations: new AffinityOperations(client), findManyPeople };
}

const BOB = {
  id: 1,
  first_name: 'Bob',
  last_name: 'Smith',
  primary_email: STORED,
  emails: [STORED],
};

// Shared by the v3 adapter and the v1/v2 output path, so both compare the same
// way. The null-vs-null case is the one with teeth: without it, an address that
// normalizes away would "match" the first person carrying no email at all.
describe('email predicate shared across the Affinity write paths', () => {
  it.each([
    ['A.E.O.N@gmx.de', 'a.e.o.n@gmx.de'],
    ['  spaced@example.com  ', 'spaced@example.com'],
    ['MiXeD@Example.COM', 'mixed@example.com'],
  ])('normalizes %s', (input, expected) => {
    expect(normalizeEmail(input)).toBe(expected);
  });

  it.each([null, undefined, '', '   '])('treats %p as no address at all', (input) => {
    expect(normalizeEmail(input)).toBeNull();
  });

  it('does not report ownership when the address normalizes away', () => {
    expect(ownsEmail([null, undefined, ''], '   ')).toBe(false);
    expect(ownsEmail(['real@example.com'], null)).toBe(false);
  });

  it('reports ownership across case and padding', () => {
    expect(ownsEmail(['a.e.o.n@gmx.de'], 'A.E.O.N@gmx.de')).toBe(true);
    expect(ownsEmail(['other@example.com', ' Real@Example.com '], 'real@example.com')).toBe(true);
    expect(ownsEmail(['other@example.com'], 'real@example.com')).toBe(false);
  });
});

describe('AffinityOperations.findMatchingPerson — email is matched the way Affinity scopes it', () => {
  it('matches an email that differs only in case', async () => {
    const { operations } = operationsWith([BOB]);

    const match = await operations.findMatchingPerson({
      name: 'Roberta Fitzwilliam-Devereux', // name has drifted; email is the identity
      email: 'B.Smith@Acme.example',
    });

    expect(match).toEqual(BOB);
  });

  it('matches an email carrying stray surrounding whitespace', async () => {
    const { operations } = operationsWith([BOB]);

    const match = await operations.findMatchingPerson({
      name: 'Roberta Fitzwilliam-Devereux',
      email: `  ${STORED} `,
    });

    expect(match).toEqual(BOB);
  });

  it('matches on a secondary email, not just the primary', async () => {
    const { operations } = operationsWith([
      { ...BOB, primary_email: 'other@acme.example', emails: ['other@acme.example', STORED] },
    ]);

    const match = await operations.findMatchingPerson({
      name: 'Roberta Fitzwilliam-Devereux',
      email: STORED.toUpperCase(),
    });

    expect(match).toEqual({ ...BOB, primary_email: 'other@acme.example', emails: ['other@acme.example', STORED] });
  });

  it('does not invent a match when the email genuinely belongs to nobody', async () => {
    const { operations, findManyPeople } = operationsWith([BOB]);

    // No email match and no name match — the caller must be free to create.
    // (Guarded so a normalization bug can't silently turn "not found" into a
    // false positive.)
    const match = await operations.findMatchingPerson({
      name: '',
      email: 'nobody@elsewhere.example',
    });

    expect(match).toBeNull();
    expect(findManyPeople).toHaveBeenCalled();
  });
});

// When no email decides, the name decides only when it is exactly a person's
// first and last name, compared as written. A near name finds nothing, and the
// write creates: the module asks no model, and the name is searched as
// written, titles and all.
describe('AffinityOperations.findMatchingPerson — the name, when no email decides', () => {
  const JANE = { id: 2, first_name: 'Jane', last_name: 'Doe', primary_email: 'jane@acme.example', emails: ['jane@acme.example'], organization_ids: [7101] };
  const JANET = { id: 3, first_name: 'Janet', last_name: 'Doe', primary_email: null, emails: [], organization_ids: [] };
  const JANE_DOE_SMITH = { id: 4, first_name: 'Jane', last_name: 'Doe-Smith', primary_email: null, emails: [], organization_ids: [7102] };

  it('the exact full name is the answer when the write carries no email', async () => {
    const { operations } = operationsWith([JANET, JANE]);

    expect(await operations.findMatchingPerson({ name: 'Jane Doe' })).toEqual(JANE);
  });

  // A write that names John Smith with an address nobody holds is not the
  // John Smith whose own addresses all differ.
  it('a person of that name who holds a different email is not the person: the write creates', async () => {
    const { operations } = operationsWith([JANET, JANE]);

    expect(await operations.findMatchingPerson({ name: 'Jane Doe', email: 'new@elsewhere.example' })).toBeNull();
  });

  it('a person of that name who holds no email is the person, whatever email the write carries', async () => {
    const noEmail = { ...JANE, primary_email: null, emails: [] };
    const { operations } = operationsWith([noEmail]);

    expect(await operations.findMatchingPerson({ name: 'Jane Doe', email: 'new@elsewhere.example' })).toEqual(noEmail);
  });

  it('near names find nothing, one or many', async () => {
    expect(await operationsWith([JANE_DOE_SMITH]).operations.findMatchingPerson({ name: 'Jane Doe' })).toBeNull();
    const { operations, findManyPeople } = operationsWith([JANE, JANET, JANE_DOE_SMITH]);
    expect(await operations.findMatchingPerson({ name: 'Doe' })).toBeNull();
    expect(findManyPeople).toHaveBeenCalledWith(expect.objectContaining({ search: 'Doe' }));
  });

  it('searches a name with a title as written, and finds nothing', async () => {
    const { operations, findManyPeople } = operationsWith([JANE]);

    expect(await operations.findMatchingPerson({ name: 'Dr. Jane Doe' })).toBeNull();
    expect(findManyPeople).toHaveBeenCalledWith(expect.objectContaining({ search: 'Dr. Jane Doe' }));
  });

  it('nothing found: nothing', async () => {
    expect(await operationsWith([]).operations.findMatchingPerson({ name: 'Jane Doe' })).toBeNull();
  });
});

// The search's order is not documented, so the first of two people with one
// name could be either: two runs might change two different people.
describe('AffinityOperations.findMatchingPerson — two people fit the name', () => {
  const JANE = { id: 2, first_name: 'Jane', last_name: 'Doe', primary_email: 'jane@acme.example', emails: ['jane@acme.example'], organization_ids: [] };
  const OTHER_JANE = { id: 5, first_name: 'Jane', last_name: 'Doe', primary_email: 'jd@beta.example', emails: ['jd@beta.example'], organization_ids: [] };
  const JANE_NO_EMAIL = { id: 6, first_name: 'Jane', last_name: 'Doe', primary_email: null, emails: [], organization_ids: [] };

  it('refuses, saying how many and to write the email', async () => {
    const { operations } = operationsWith([JANE, OTHER_JANE]);

    await expect(operations.findMatchingPerson({ name: 'Jane Doe' })).rejects.toThrow(
      '2 people in Affinity are named "Jane Doe", so the write cannot tell which one to change. ' +
        "Write the person's Email, and the write finds them by their email. " +
        'They are: id 2 "Jane Doe"; id 5 "Jane Doe".',
    );
  });

  it('an email one of them holds decides', async () => {
    const { operations } = operationsWith([JANE, OTHER_JANE]);

    expect(await operations.findMatchingPerson({ name: 'Jane Doe', email: 'JD@beta.example' })).toEqual(OTHER_JANE);
  });

  it('people whose emails differ from the written one do not count', async () => {
    const { operations } = operationsWith([JANE, OTHER_JANE, JANE_NO_EMAIL]);

    expect(await operations.findMatchingPerson({ name: 'Jane Doe', email: 'new@elsewhere.example' })).toEqual(JANE_NO_EMAIL);
  });
});

// ---------------------------------------------------------------------------
// createPerson — Affinity demands a first AND a last name. A program writes
// both halves; the author's own split is written as given.
// ---------------------------------------------------------------------------

function operationsCreating() {
  const createPerson = jest.fn(async () => ({ id: 77 }));
  const client = { createPerson } as unknown as AffinityAPIClient;
  return { operations: new AffinityOperations(client), createPerson };
}

describe('AffinityOperations.createPerson — the first/last pair Affinity requires', () => {
  beforeEach(() => {
    jest.clearAllMocks();
  });

  it("writes the author's own split verbatim", async () => {
    const { operations, createPerson } = operationsCreating();

    await operations.createPerson({
      name: 'Hong Yan Hank Wu',
      firstName: 'Hong Yan Hank',
      lastName: 'Wu',
      email: 'hank@acme.example',
    });

    expect(createPerson).toHaveBeenCalledWith(
      expect.objectContaining({ firstName: 'Hong Yan Hank', lastName: 'Wu' }),
    );
  });

  // Only a Person valued custom field written as a name reaches a create with
  // one undivided name; it is split at the last token.
  it('splits one undivided name at its last token', async () => {
    const { operations, createPerson } = operationsCreating();

    await operations.createPerson({ name: 'Hong Yan Hank Wu' });

    expect(createPerson).toHaveBeenCalledWith(
      expect.objectContaining({ firstName: 'Hong Yan Hank', lastName: 'Wu' }),
    );
  });

  it('leaves the surname blank for a mononym rather than inventing one', async () => {
    const { operations, createPerson } = operationsCreating();

    await operations.createPerson({ name: 'Cher' });

    expect(createPerson).toHaveBeenCalledWith(
      expect.objectContaining({ firstName: 'Cher', lastName: '' }),
    );
  });

  it('honours a half-authored split instead of re-deriving it', async () => {
    const { operations, createPerson } = operationsCreating();

    await operations.createPerson({ name: 'Wu', lastName: 'Wu' });

    expect(createPerson).toHaveBeenCalledWith(
      expect.objectContaining({ firstName: '', lastName: 'Wu' }),
    );
  });

  it('creates nobody from a nameless write', async () => {
    const { operations, createPerson } = operationsCreating();

    expect(await operations.createPerson({ name: '   ' })).toBeNull();
    expect(createPerson).not.toHaveBeenCalled();
  });
});

// A Person valued custom field written as a name finds its person by the
// same rules, and creates one when none finds it, as before 0.18 when the
// model found no match.
describe('a Person valued field written by name', () => {
  const ADA = { id: 5, first_name: 'Ada', last_name: 'Veltha', primary_email: null, emails: [] };

  function operationsOver(people: Person[]) {
    const createPerson = jest.fn(async () => ({ id: 88 }));
    const findManyPeople = jest.fn(async ({ search }: { search: string }) =>
      people.filter((p) => `${p.first_name} ${p.last_name}`.toLowerCase().includes(search.toLowerCase())),
    );
    const client = { findManyPeople, createPerson } as unknown as AffinityAPIClient;
    return { operations: new AffinityOperations(client), createPerson };
  }

  const FOUNDERS = { id: 300, name: 'Founders', list_id: null, enrichment_source: 'none', value_type: valueType.PERSON, allows_multiple: true, dropdown_options: [] };
  const checkedFounders = (operations: AffinityOperations, name: string) => {
    Object.assign(operations.getClient(), { getFields: jest.fn(async () => [FOUNDERS]) });
    return checkCustomFieldValues(operations, { entityType: 'organization', fieldValues: { Founders: name } });
  };

  it('the exact full name is the person', async () => {
    const { operations, createPerson } = operationsOver([ADA]);

    expect((await checkedFounders(operations, 'Ada Veltha')).values[0].send).toEqual({ kind: 'reference', found: expect.objectContaining({ id: 5 }) });
    expect(createPerson).not.toHaveBeenCalled();
  });

  it('a near name finds no person, so the write creates one', async () => {
    const { operations, createPerson } = operationsOver([ADA]);

    expect((await checkedFounders(operations, 'Ada Velt')).values[0].send).toEqual({ kind: 'reference', found: null });
    expect(createPerson).not.toHaveBeenCalled();
  });

  it('a name two people have refuses before anything is written, naming the field', async () => {
    const TWIN = { ...ADA, id: 6 };
    const { operations, createPerson } = operationsOver([ADA, TWIN]);
    const FOUNDERS = { id: 300, name: 'Founders', list_id: null, enrichment_source: 'none', value_type: valueType.PERSON, allows_multiple: true, dropdown_options: [] };
    const getFields = jest.fn(async () => [FOUNDERS]);
    Object.assign(operations.getClient(), { getFields });

    await expect(
      checkCustomFieldValues(operations, { entityType: 'organization', fieldValues: { Founders: 'Ada Veltha' } }),
    ).rejects.toThrow(
      '2 people in Affinity are named "Ada Veltha", so the field "Founders" cannot tell which one to point at. ' +
        "Write the person with their Email and link them through the field's edge. " +
        'They are: id 5 "Ada Veltha"; id 6 "Ada Veltha".',
    );
    expect(createPerson).not.toHaveBeenCalled();
  });
});
