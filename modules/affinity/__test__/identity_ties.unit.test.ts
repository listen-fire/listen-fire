// Every exact rule (domain, email, name) decides through one function: the
// user's own records are preferred over ones only on Affinity's global list,
// one record left is adopted, two of the same standing refuse the write.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { AffinityAPIClient } from '../api_client';
import { AffinityAmbiguousMatch, findMatchingOrganisation } from '../common';
import { AffinityOperations } from '../operations';
import { globalFetch } from './global_fetch';

type Org = { id: number; name: string; domain: string; domains: string[]; global: boolean };

const org = (id: number, domain: string, extra: Partial<Org> = {}): Org => ({ id, name: `Acme ${id}`, domain, domains: [domain], global: false, ...extra });

function fakeClient(orgs: Org[]) {
  return { findManyOrganisations: jest.fn(async () => orgs) } as unknown as AffinityAPIClient;
}

describe('a domain held by more than one organisation', () => {
  it('two of the user\'s own companies refuse', async () => {
    await expect(findMatchingOrganisation(fakeClient([org(1, 'acme.com'), org(2, 'acme.com')]), { name: 'Acme', domain: 'acme.com' })).rejects.toBeInstanceOf(AffinityAmbiguousMatch);
  });

  it('one own and one global: the own is adopted, whichever comes first', async () => {
    const own = org(2, 'acme.com');
    const global = org(1, 'acme.com', { global: true });
    expect(await findMatchingOrganisation(fakeClient([global, own]), { name: 'Acme', domain: 'acme.com' })).toEqual(own);
  });

  it('two global ones, none of the user\'s own, refuse', async () => {
    await expect(
      findMatchingOrganisation(fakeClient([org(1, 'acme.com', { global: true }), org(2, 'acme.com', { global: true })]), { name: 'Acme', domain: 'acme.com' }),
    ).rejects.toBeInstanceOf(AffinityAmbiguousMatch);
  });

  it('a global company alone, holding the domain, is adopted', async () => {
    const global = org(1, 'acme.com', { global: true });
    expect(await findMatchingOrganisation(fakeClient([global]), { name: 'Other', domain: 'acme.com' })).toEqual(global);
  });

  it('a www difference is the same domain: two companies, one stored with www, refuse', async () => {
    await expect(
      findMatchingOrganisation(fakeClient([org(1, 'www.acme.com'), org(2, 'acme.com')]), { name: 'Acme', domain: 'https://www.acme.com/' }),
    ).rejects.toBeInstanceOf(AffinityAmbiguousMatch);
  });

  it('a www difference alone still adopts the one company', async () => {
    const stored = org(1, 'www.acme.com');
    expect(await findMatchingOrganisation(fakeClient([stored]), { name: 'Acme', domain: 'acme.com' })).toEqual(stored);
  });
});

describe('two people holding one email', () => {
  const person = (id: number, primary: string | null, emails: string[]) => ({ id, first_name: 'Jo', last_name: `P${id}`, primary_email: primary, emails });
  const match = (people: ReturnType<typeof person>[]) => {
    const client = { findManyPeople: jest.fn(async () => people) } as unknown as AffinityAPIClient;
    return new AffinityOperations(client).findMatchingPerson({ name: 'Jo C', email: 'jo@x.test' });
  };

  it('two who hold it as primary refuse the write', async () => {
    await expect(match([person(1, 'jo@x.test', ['jo@x.test']), person(2, 'JO@x.test', ['JO@x.test'])])).rejects.toBeInstanceOf(AffinityAmbiguousMatch);
  });

  it('two who hold it only as a secondary email, none as primary, refuse the write', async () => {
    await expect(match([person(1, 'a@x.test', ['a@x.test', 'jo@x.test']), person(2, null, ['JO@x.test'])])).rejects.toBeInstanceOf(AffinityAmbiguousMatch);
  });

  it('the one who holds it as primary is adopted over one who holds it as a secondary email, in either order', async () => {
    const primary = person(1, 'jo@x.test', ['jo@x.test']);
    const secondary = person(2, 'other@x.test', ['other@x.test', 'jo@x.test']);
    expect(await match([primary, secondary])).toEqual(primary);
    expect(await match([secondary, primary])).toEqual(primary);
  });
});

// The early stop used to answer from the first 50 once it held a record with
// the host, so a second one further on went unseen.
describe('a second holder past the first 50 records', () => {
  function serve(records: Record<string, unknown>[]) {
    const sizes: string[] = [];
    global.fetch = jest.fn(async (url: URL | RequestInfo) => {
      const parsed = new URL(String(url));
      const size = Number(parsed.searchParams.get('page_size') ?? 500);
      const start = Number(parsed.searchParams.get('page_token') ?? 0);
      sizes.push(String(size));
      const body = {
        organizations: records.slice(start, start + size),
        ...(start + size < records.length ? { next_page_token: String(start + size) } : {}),
      };
      return new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
    }) as unknown as typeof fetch;
    return sizes;
  }
  const client = () => new AffinityAPIClient({ apiKey: 'ties', baseUrl: 'https://affinity.test', fetch: globalFetch });
  const many = (n: number, holders: number[]) =>
    Array.from({ length: n }, (_, i) => ({ id: i + 1, name: `N${i}`, domain: holders.includes(i) ? 'acme.com' : `s${i}.acme.com.example`, domains: [], global: false }));

  it('is seen: the search reads on past the first page', async () => {
    const sizes = serve(many(80, [10, 70]));
    await expect(findMatchingOrganisation(client(), { name: 'Acme', domain: 'acme.com' })).rejects.toBeInstanceOf(AffinityAmbiguousMatch);
    expect(sizes).toEqual(['50', '500']);
  });

  it('a search cut short at 500 refuses by name, since a tie cannot be ruled out', async () => {
    serve(many(520, [10]));
    await expect(findMatchingOrganisation(client(), { name: 'Acme', domain: 'acme.com' })).rejects.toThrow(
      'AffinityAdapter: Affinity holds more than 500 records for "acme.com", so the write cannot rule out a second one that fits; write a more specific Domain or Email.',
    );
  });
});

describe('the refusal for a tie names the tied records', () => {
  it('a domain tie: each record by id, name and the domain, at most five, then how many more', async () => {
    const eight = Array.from({ length: 8 }, (_, i) => org(i + 1, 'acme.com'));
    await expect(findMatchingOrganisation(fakeClient(eight), { name: 'Acme', domain: 'www.acme.com' })).rejects.toThrow(
      'AffinityAdapter: 8 organisations in Affinity hold the domain "acme.com", so the write cannot tell which one to change. Merge them in Affinity. ' +
        'They are: id 1 "Acme 1" (domain acme.com); id 2 "Acme 2" (domain acme.com); id 3 "Acme 3" (domain acme.com); id 4 "Acme 4" (domain acme.com); id 5 "Acme 5" (domain acme.com) and 3 more.',
    );
  });

  it('an email tie: each person by id, name and the email, and no other field', async () => {
    const people = [
      { id: 1, first_name: 'Jo', last_name: 'A', primary_email: 'other@x.test', emails: ['other@x.test', 'jo@x.test', 'private@x.test'] },
      { id: 2, first_name: 'Jo', last_name: 'B', primary_email: null, emails: ['JO@x.test'] },
    ];
    const client = { findManyPeople: jest.fn(async () => people) } as unknown as AffinityAPIClient;
    await expect(new AffinityOperations(client).findMatchingPerson({ name: 'Jo C', email: 'Jo@x.test' })).rejects.toThrow(
      'AffinityAdapter: 2 people in Affinity hold the email "jo@x.test", so the write cannot tell which one to change. Merge them in Affinity. ' +
        'They are: id 1 "Jo A" (email jo@x.test); id 2 "Jo B" (email jo@x.test).',
    );
  });
});
