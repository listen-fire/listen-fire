// `matchPerson` is a person write's identity search. A rule decides when it
// can: an email the person holds, then the exact full name. When no rule
// decides, it answers every person the name search found and chooses none;
// the engine's judge chooses. Email matching decides create-vs-reconcile, and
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

describe('AffinityOperations.matchPerson — email is matched the way Affinity scopes it', () => {
  it('matches an email that differs only in case', async () => {
    const { operations } = operationsWith([BOB]);

    const match = await operations.matchPerson({
      name: 'Roberta Fitzwilliam-Devereux', // name has drifted; email is the identity
      email: 'B.Smith@Acme.example',
    });

    expect(match).toEqual({ kind: 'decided', rule: 'email', person: BOB });
  });

  it('matches an email carrying stray surrounding whitespace', async () => {
    const { operations } = operationsWith([BOB]);

    const match = await operations.matchPerson({
      name: 'Roberta Fitzwilliam-Devereux',
      email: `  ${STORED} `,
    });

    expect(match).toEqual({ kind: 'decided', rule: 'email', person: BOB });
  });

  it('matches on a secondary email, not just the primary', async () => {
    const { operations } = operationsWith([
      { ...BOB, primary_email: 'other@acme.example', emails: ['other@acme.example', STORED] },
    ]);

    const match = await operations.matchPerson({
      name: 'Roberta Fitzwilliam-Devereux',
      email: STORED.toUpperCase(),
    });

    expect(match).toEqual({ kind: 'decided', rule: 'email', person: { ...BOB, primary_email: 'other@acme.example', emails: ['other@acme.example', STORED] } });
  });

  it('does not invent a match when the email genuinely belongs to nobody', async () => {
    const { operations, findManyPeople } = operationsWith([BOB]);

    // No email match and no name match — the caller must be free to create.
    // (Guarded so a normalization bug can't silently turn "not found" into a
    // false positive.)
    const match = await operations.matchPerson({
      name: '',
      email: 'nobody@elsewhere.example',
    });

    expect(match).toEqual({ kind: 'candidates', people: [] });
    expect(findManyPeople).toHaveBeenCalled();
  });
});

// When no email decides, the name decides only when it is exactly a person's
// first and last name. A near name is a candidate and nothing more: the module
// asks no model, and the name is searched as written, titles and all.
describe('AffinityOperations.matchPerson — the name, when no email decides', () => {
  const JANE = { id: 2, first_name: 'Jane', last_name: 'Doe', primary_email: 'jane@acme.example', emails: ['jane@acme.example'], organization_ids: [7101] };
  const JANET = { id: 3, first_name: 'Janet', last_name: 'Doe', primary_email: null, emails: [], organization_ids: [] };
  const JANE_DOE_SMITH = { id: 4, first_name: 'Jane', last_name: 'Doe-Smith', primary_email: null, emails: [], organization_ids: [7102] };

  it('(b) the exact full name is the answer', async () => {
    const { operations } = operationsWith([JANET, JANE]);

    expect(await operations.matchPerson({ name: 'Jane Doe', email: 'new@elsewhere.example' })).toEqual({ kind: 'decided', rule: 'exact name', person: JANE });
  });

  it('(c) several near names: every one, and no choice made', async () => {
    const { operations, findManyPeople } = operationsWith([JANE, JANET, JANE_DOE_SMITH]);

    const match = await operations.matchPerson({ name: 'Doe' });

    expect(findManyPeople).toHaveBeenCalledWith(expect.objectContaining({ search: 'Doe' }));
    expect(match).toEqual({ kind: 'candidates', people: [JANE, JANET, JANE_DOE_SMITH] });
  });

  it('searches a name with a title as written', async () => {
    const { operations, findManyPeople } = operationsWith([JANE]);

    expect(await operations.matchPerson({ name: 'Dr. Jane Doe' })).toEqual({ kind: 'candidates', people: [] });
    expect(findManyPeople).toHaveBeenCalledWith(expect.objectContaining({ search: 'Dr. Jane Doe' }));
  });

  it('(d) nothing found: no candidates', async () => {
    const { operations } = operationsWith([]);

    expect(await operations.matchPerson({ name: 'Jane Doe' })).toEqual({ kind: 'candidates', people: [] });
  });

  it('findMatchingPerson answers only what a rule decided', async () => {
    const { operations } = operationsWith([JANE, JANET]);

    expect(await operations.findMatchingPerson({ name: 'Jane Doe' })).toEqual(JANE);
    expect(await operations.findMatchingPerson({ name: 'Doe' })).toBeNull();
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
