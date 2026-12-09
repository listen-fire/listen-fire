// Pipedrive adapter against the fake Pipedrive: the entry surface and what the
// checker projects from it, reading each kind, following a deal to its person
// and organization and a person to its organization without an id, paging, and
// creating a person.

import { ADAPTER_META_TYPE_ID, instanceSchemaFromDescriptors, makeMetaPosition, type SourcePosition } from 'movement-engine/public/catalog';
import { userEditContext } from 'engine-contracts';

import { PipedriveAdapter } from '../adapter';
import { PipedriveClient } from '../api_client';
import { startFakePipedrive, type FakePipedrive } from './fake_pipedrive';
import { pipedriveDeal, pipedriveOrganization, pipedrivePerson } from './fixtures';

const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };
const TOKEN = 'test-token';

let fake: FakePipedrive;
let adapter: PipedriveAdapter;

beforeEach(async () => {
  fake = await startFakePipedrive({ apiToken: TOKEN });
  fake.organization(pipedriveOrganization());
  fake.organization(pipedriveOrganization({ id: 8, name: 'Globex' }));
  fake.person(pipedrivePerson());
  fake.person(pipedrivePerson({ id: 6, name: 'Grace Hopper', first_name: 'Grace', last_name: 'Hopper', org_id: null, emails: [] }));
  fake.deal(pipedriveDeal());
  fake.deal(pipedriveDeal({ id: 12, title: 'Globex pilot', person_id: null, org_id: 8, status: 'won' }));
  fake.deal(pipedriveDeal({ id: 13, title: 'Orphan', person_id: null, org_id: null }));
  adapter = new PipedriveAdapter(async () => new PipedriveClient({ apiToken: TOKEN, baseUrl: fake.url, fetch, log, retry: { attempts: 1 } }));
});

afterEach(async () => {
  await fake.close();
});

const meta = (): SourcePosition => makeMetaPosition('pipedrive');

async function walk(from: SourcePosition, edge: string, extra: { limit?: number } = {}): Promise<SourcePosition[]> {
  return (await adapter.getRelated({ position: from, fieldId: edge, direction: 'outgoing', ...extra })).map((r) => r.position);
}

async function read(position: SourcePosition | undefined, field: string): Promise<unknown> {
  if (position === undefined) throw new Error(`no position to read ${field} of`);
  return adapter.getFieldValue({ position, fieldId: field });
}

describe('PipedriveAdapter surface', () => {
  it('projects to a checker schema: three collections, the deal’s and person’s links, a writable Person', async () => {
    const entries = await adapter.listEntryPoints();
    const descriptors = new Map(
      (await Promise.all(entries.map(async (e) => [e.typeId, await adapter.describe(e.typeId)] as const))).flatMap(([id, d]) => (d ? [[id, d] as const] : [])),
    );
    const metaDescriptor = await adapter.describe(ADAPTER_META_TYPE_ID);
    const { schema, notes } = instanceSchemaFromDescriptors({
      adapterType: 'pipedrive',
      entries,
      descriptors,
      ...(metaDescriptor !== null ? { metaDescriptor } : {}),
      supportsInPlaceUpdate: false,
    });
    expect(Object.keys(schema.collections).sort()).toEqual(['Deals', 'Organizations', 'Persons']);
    expect(Object.keys(schema.positions['Deal']?.edges ?? {}).sort()).toEqual(['Organization', 'Person']);
    expect(Object.keys(schema.positions['Person']?.edges ?? {})).toEqual(['Organization']);
    expect(schema.writableRoots).toHaveProperty('Person');
    expect(schema.writableRoots).not.toHaveProperty('Deal');
    expect(schema.writableRoots).not.toHaveProperty('Organization');
    expect(notes.filter((n) => n.includes('root descriptor'))).toEqual([]);
  });

  it('declares only a person’s name, email and phone as writable', async () => {
    const person = await adapter.describe('Person');
    expect(person?.fields.filter((f) => f.writable).map((f) => f.displayName)).toEqual(['Name', 'Email', 'Phone']);
    for (const type of ['Deal', 'Organization']) expect((await adapter.describe(type))?.fields.filter((f) => f.writable)).toEqual([]);
  });
});

describe('reading', () => {
  it('lists deals, persons and organizations with their fields', async () => {
    const deals = await walk(meta(), 'Deals');
    expect(await Promise.all(deals.map((d) => read(d, 'Title')))).toEqual(['Acme renewal', 'Globex pilot', 'Orphan']);
    expect(await read(deals[0], 'Value')).toBe(5000);
    expect(await read(deals[0], 'Status')).toBe('open');
    expect(await read(deals[1], 'Status')).toBe('won');

    const persons = await walk(meta(), 'Persons');
    expect(await Promise.all(persons.map((p) => read(p, 'Name')))).toEqual(['Ada Lovelace', 'Grace Hopper']);
    expect(await read(persons[0], 'Email')).toBe('ada@acme.example');
    expect(await read(persons[0], 'Phone')).toBe('+441234567');
    expect(await read(persons[1], 'Email')).toBeNull();

    const organizations = await walk(meta(), 'Organizations');
    expect(await Promise.all(organizations.map((o) => read(o, 'Name')))).toEqual(['Acme Corp', 'Globex']);
    expect(await read(organizations[0], 'Address')).toBe('1 Main St, Springfield');
  });

  it('stops at a LIMIT without paging the rest', async () => {
    const first = await walk(meta(), 'Deals', { limit: 2 });
    expect(first).toHaveLength(2);
    expect(fake.requests.map((r) => r.path)).toEqual(['/api/v2/deals?limit=2']);
  });

  it('pages by cursor until Pipedrive names none', async () => {
    for (let id = 100; id < 100 + 1200; id++) fake.organization(pipedriveOrganization({ id, name: `Org ${id}` }));
    const all = await walk(meta(), 'Organizations');
    expect(all).toHaveLength(1202);
    expect(fake.requests).toHaveLength(3);
    expect(fake.requests[1]?.path).toMatch(/cursor=/);
  });

  it('sends the API token as x-api-token, never in the query', async () => {
    await walk(meta(), 'Persons');
    expect(fake.requests.map((r) => [r.token, r.path.includes('api_token')])).toEqual([[TOKEN, false]]);
  });
});

describe('following links without an id', () => {
  it('goes from a deal to its person and its organization, and from a person to hers', async () => {
    const [acme] = await walk(meta(), 'Deals');
    const [person] = await walk(acme as SourcePosition, 'Person');
    expect(await read(person, 'Name')).toBe('Ada Lovelace');
    const [dealsOrganization] = await walk(acme as SourcePosition, 'Organization');
    expect(await read(dealsOrganization, 'Name')).toBe('Acme Corp');
    const [employer] = await walk(person as SourcePosition, 'Organization');
    expect(await read(employer, 'Name')).toBe('Acme Corp');
  });

  it('lands on nothing when a record is linked to none', async () => {
    const deals = await walk(meta(), 'Deals');
    expect(await walk(deals[1] as SourcePosition, 'Person')).toEqual([]);
    expect(await walk(deals[2] as SourcePosition, 'Organization')).toEqual([]);
    const persons = await walk(meta(), 'Persons');
    expect(await walk(persons[1] as SourcePosition, 'Organization')).toEqual([]);
  });

  it('lands on nothing, not an error, when the linked record is gone', async () => {
    fake.deal(pipedriveDeal({ id: 14, title: 'Dangling', person_id: 999, org_id: 998 }));
    const dangling = (await walk(meta(), 'Deals')).find((d) => d.identity.kind === 'stable' && d.identity.recordId === '14');
    expect(await walk(dangling as SourcePosition, 'Person')).toEqual([]);
    expect(await walk(dangling as SourcePosition, 'Organization')).toEqual([]);
  });

  it('reads a linked record by one request, not a listing', async () => {
    const [acme] = await walk(meta(), 'Deals');
    fake.requests.length = 0;
    await walk(acme as SourcePosition, 'Person');
    expect(fake.requests.map((r) => r.path)).toEqual(['/api/v2/persons/5']);
  });
});

describe('creating a person', () => {
  const write = (fields: Record<string, unknown>) => adapter.createRecord({ recordType: 'Person', fields, mutationContext: userEditContext('test') });

  it('posts the name and the primary email and phone, and answers the created person', async () => {
    const created = await write({ Name: ' Katherine Johnson ', Email: 'kj@example.com', Phone: '+1555' });
    expect(created).toMatchObject({ adapterType: 'pipedrive', recordType: 'Person', externalId: '1000', data: { name: 'Katherine Johnson', email: 'kj@example.com', phone: '+1555' } });
    expect(fake.requests.at(-1)?.body).toEqual({
      name: 'Katherine Johnson',
      emails: [{ value: 'kj@example.com', primary: true }],
      phones: [{ value: '+1555', primary: true }],
    });
    expect(fake.persons().map((p) => p['name'])).toContain('Katherine Johnson');
    const [again] = (await walk(meta(), 'Persons')).filter((p) => p.identity.kind === 'stable' && p.identity.recordId === '1000');
    expect(await read(again, 'Name')).toBe('Katherine Johnson');
  });

  it('needs a name, and sends nothing without one', async () => {
    await expect(write({ Email: 'x@example.com' })).rejects.toThrow(/`Name` is required/);
    expect(fake.requests).toEqual([]);
  });

  it('refuses to create a deal or organization, and to update or delete', async () => {
    await expect(adapter.createRecord({ recordType: 'Deal', fields: { Title: 'x' }, mutationContext: userEditContext('test') })).rejects.toThrow(/creates a Person only/);
    await expect(adapter.updateRecord()).rejects.toThrow(/not supported/);
    await expect(adapter.deleteRecord()).rejects.toThrow(/not supported/);
  });
});

describe('refusals', () => {
  it('names the credential when Pipedrive refuses the token', async () => {
    const wrong = new PipedriveAdapter(async () => new PipedriveClient({ apiToken: 'nope', baseUrl: fake.url, fetch, log, retry: { attempts: 1 } }));
    await expect(wrong.getRelated({ position: meta(), fieldId: 'Deals', direction: 'outgoing' })).rejects.toThrow(/refused the API token \(401\).*apiToken of the @lf\/pipedrive credential/);
  });
});
