jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { makeMetaPosition, makeStablePosition } from 'movement-engine/public/catalog';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { AttioAdapter } from '../adapter';
import { AttioAPIClient } from '../api_client';
import { attributePagesFrom, judgeCandidatesFrom } from '../settings';
import { testHost } from './fake_host';

const PAGE = 500;

/** An Attio that holds this many attributes and answers pages of them, and none past what it holds. A broken loop fails in seconds: it answers at most `mostRequests`. */
function attioWith(attributes: number, mostRequests = 30) {
  const offsets: number[] = [];
  const fetchMock = jest.fn(async (input: unknown) => {
    const url = new URL(String(input));
    const offset = Number(url.searchParams.get('offset'));
    offsets.push(offset);
    if (offsets.length > mostRequests) throw new Error('the fake answers no more requests');
    const count = Math.max(0, Math.min(PAGE, attributes - offset));
    const data = Array.from({ length: count }, (_, n) => ({
      id: { workspace_id: 'w', object_id: 'o', attribute_id: `a${offset + n}` },
      api_slug: `slug_${offset + n}`,
      title: `Title ${offset + n}`,
      description: null,
      type: 'text',
      is_multiselect: false,
      is_unique: false,
      is_required: false,
      is_writable: true,
      is_system_attribute: false,
      relationship: null,
      config: {},
    }));
    return new Response(JSON.stringify({ data }), { status: 200 });
  });
  global.fetch = fetchMock as unknown as typeof fetch;
  return { offsets };
}

function clientWith(attributePages?: number) {
  return new AttioAPIClient(
    { accessToken: 't', baseUrl: 'http://attio.test' },
    { retry: { sleep: async () => undefined }, ...(attributePages !== undefined ? { attributePages: () => attributePages } : {}) },
  );
}

describe('the attributes of an object are read to the end', () => {
  it('reads every page up to the ceiling, with the one request that shows nothing is left', async () => {
    const { offsets } = attioWith(1000);
    const attributes = await clientWith(2).listAttributes({ objectId: 'o' });
    expect(attributes).toHaveLength(1000);
    expect(offsets).toEqual([0, 500, 1000]);
  });

  it('fails by name past attribute_pages, saying how far it got and the setting that raises it', async () => {
    const { offsets } = attioWith(1500);
    await expect(clientWith(2).listAttributes({ objectId: 'o' })).rejects.toThrow(
      '@lf/attio: reading the attributes of the object o stopped after 2 pages (1000 attributes) with more still to read. Raise the setting attribute_pages (now 2) to read more.',
    );
    expect(offsets).toEqual([0, 500, 1000]);
  });

  it('names the list when it is a list that is cut', async () => {
    attioWith(1500);
    await expect(clientWith(1).listAttributes({ listId: 'l' })).rejects.toThrow('the attributes of the list l stopped after 1 pages (500 attributes)');
  });

  it('keeps 20 pages (10,000 attributes) as the default, where it used to stop without a word', async () => {
    const { offsets } = attioWith(10_500, 40);
    await expect(clientWith().listAttributes({ objectId: 'o' })).rejects.toThrow('stopped after 20 pages (10000 attributes)');
    expect(offsets).toHaveLength(21);
  });

  it('reads the setting as a whole number of at least 1, and fails naming it otherwise', () => {
    expect(attributePagesFrom({})).toBe(20);
    expect(attributePagesFrom({ attribute_pages: '3' })).toBe(3);
    expect(() => attributePagesFrom({ attribute_pages: '0' })).toThrow('the setting attribute_pages must be a whole number, at least 1; it is "0"');
    expect(() => judgeCandidatesFrom({ judge_candidates: 'x' })).toThrow('the setting judge_candidates must be a whole number from 1 to 1000; it is "x"');
    expect(judgeCandidatesFrom({})).toBe(10);
  });
});

describe('a write whose search for a match found more records than the judge takes', () => {
  function adapterFinding(count: number, judgeCandidates?: number) {
    const requested: number[] = [];
    const host = { ...testHost('team-judge'), ...(judgeCandidates !== undefined ? { judgeCandidates: () => judgeCandidates } : {}) };
    const adapter = new AttioAdapter(host);
    const client = {
      listObjects: async () => [{ id: 'obj-deals', name: 'Deals', singular: 'Deal', slug: 'deals' }],
      listLists: async () => [],
      listAttributes: async () => [{ id: 'attr-dname', name: 'Name', type: 'text', apiSlug: 'name', isMulti: false }],
      // Attio answers at most 500 a page here, whatever limit it is asked.
      queryRecordsWithFilter: async ({ limit, offset = 0 }: { limit: number; offset?: number }) => {
        requested.push(limit);
        if (requested.length > 10) throw new Error('the fake answers no more queries');
        return Array.from({ length: Math.max(0, Math.min(count - offset, limit, 500)) }, (_, n) => ({ id: { record_id: `rec-${offset + n}` }, values: {} }));
      },
    };
    Reflect.set(adapter, 'getApiClient', async () => client);
    return { adapter, requested };
  }
  const resolve = (adapter: AttioAdapter) =>
    adapter.resolveEntity({ recordType: 'Deals', candidates: [], constraints: { any: [{ all: [{ field: 'name' }] }] }, record: { name: 'Series A' } } as never);

  it('asks for one more than the judge takes, and hands over exactly the judge’s number when no more fit', async () => {
    const { adapter, requested } = adapterFinding(10);
    const result = await resolve(adapter);
    expect(requested).toEqual([11]);
    expect(result.candidates).toHaveLength(10);
  });

  it('refuses the write by name when more fit than the judge takes', async () => {
    const { adapter } = adapterFinding(50);
    const failure = await resolve(adapter).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(WriteNotAppliedError);
    expect(String(failure)).toContain(
      'more than 10 Deals records in Attio fit the written unique by fields, and the judge takes at most 10 candidates (the setting judge_candidates)',
    );
    expect(String(failure)).toContain('listen-fire connect @lf/attio --setting judge_candidates=20');
  });

  it('fails the write by name, and offers no "no match", when the search for a match fails', async () => {
    const { adapter } = adapterFinding(0);
    const client = await Reflect.get(adapter, 'getApiClient').call(adapter);
    Reflect.set(client, 'queryRecordsWithFilter', async () => {
      throw new Error('Attio API 503 on POST /v2/objects/deals/records/query: unavailable');
    });
    const failure = await resolve(adapter).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(WriteNotAppliedError);
    expect(String(failure)).toContain(
      'AttioAdapter: the search for a Deals record that already fits the written unique by fields failed, so the write cannot tell whether it would create a second one. Nothing was written. Attio said: Attio API 503 on POST /v2/objects/deals/records/query: unavailable',
    );
  });

  it('fails the write by name when the attributes the search is built from cannot be read', async () => {
    const { adapter, requested } = adapterFinding(0);
    const client = await Reflect.get(adapter, 'getApiClient').call(adapter);
    Reflect.set(client, 'listAttributes', async () => {
      throw new Error('@lf/attio: reading the attributes of the object obj-deals stopped after 20 pages (10000 attributes) with more still to read. Raise the setting attribute_pages (now 20) to read more.');
    });
    const failure = await resolve(adapter).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(WriteNotAppliedError);
    expect(String(failure)).toContain('AttioAdapter: the search for a Deals record that already fits the written unique by fields could not be built: reading the attributes of Deals failed. Nothing was written. Attio said: @lf/attio: reading the attributes');
    expect(requested).toEqual([]);
  });

  it('sees more than the judge takes past one page, in pages of 500, whatever Attio does with a large limit (A2)', async () => {
    const { adapter, requested } = adapterFinding(700, 600);
    const failure = await resolve(adapter).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(WriteNotAppliedError);
    expect(String(failure)).toContain('more than 600 Deals records in Attio fit the written unique by fields');
    expect(requested).toEqual([500, 101]);

    const fits = adapterFinding(600, 600);
    expect((await resolve(fits.adapter)).candidates).toHaveLength(600);
    expect(fits.requested).toEqual([500, 101]);
  });

  it('counts at judge_candidates 500 and 1,000: exactly the number passes, one more refuses (I7)', async () => {
    const at500 = adapterFinding(500, 500);
    expect((await resolve(at500.adapter)).candidates).toHaveLength(500);
    expect(at500.requested).toEqual([500, 1]);
    const past500 = adapterFinding(501, 500);
    expect(await resolve(past500.adapter).catch((error: unknown) => error)).toBeInstanceOf(WriteNotAppliedError);
    expect(past500.requested).toEqual([500, 1]);

    const at1000 = adapterFinding(1000, 1000);
    expect((await resolve(at1000.adapter)).candidates).toHaveLength(1000);
    expect(at1000.requested).toEqual([500, 500, 1]);
    const past1000 = adapterFinding(1001, 1000);
    expect(String(await resolve(past1000.adapter).catch((error: unknown) => error))).toContain('more than 1000 Deals records in Attio fit the written unique by fields');
    expect(past1000.requested).toEqual([500, 500, 1]);
  });

  it('bounds judge_candidates at 1000', () => {
    expect(judgeCandidatesFrom({ judge_candidates: '1000' })).toBe(1000);
    expect(() => judgeCandidatesFrom({ judge_candidates: '1001' })).toThrow('the setting judge_candidates must be a whole number from 1 to 1000; it is "1001"');
  });

  it('takes the judge’s number from the setting', async () => {
    const { adapter, requested } = adapterFinding(25, 30);
    const result = await resolve(adapter);
    expect(requested).toEqual([31]);
    expect(result.candidates).toHaveLength(25);
  });
});

describe('a list whose type cannot be built', () => {
  function adapterWithList(failing: { lists?: Error; attributes?: Error }) {
    const adapter = new AttioAdapter(testHost(`team-a3-${failing.lists ? 'lists' : 'attributes'}`));
    const client = {
      listObjects: async () => [{ id: 'deals', name: 'Deal', singular: 'Deal', slug: 'deals' }],
      listLists: async () => {
        if (failing.lists) throw failing.lists;
        return [{ id: 'list-big', name: 'Big List', parentObjectSlugs: ['deals'], apiSlug: 'big_list' }];
      },
      listAttributes: async ({ listId }: { listId?: string }) => {
        if (listId !== undefined && failing.attributes) throw failing.attributes;
        return [{ id: 'a-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false }];
      },
    };
    Reflect.set(adapter, 'getApiClient', async () => client);
    return adapter;
  }

  it('fails the describe naming why, when the list\'s attributes cannot be read, rather than leave the type out (A3)', async () => {
    const cut = new Error('@lf/attio: reading the attributes of the list list-big stopped after 20 pages (10000 attributes) with more still to read. Raise the setting attribute_pages (now 20) to read more.');
    await expect(adapterWithList({ attributes: cut }).describe('Big List')).rejects.toThrow('Raise the setting attribute_pages (now 20)');
  });

  it('fails naming why when the lists cannot be read, and does not keep an empty list of lists', async () => {
    const adapter = adapterWithList({ lists: new Error('Attio Error: 503 (Service Unavailable): down') });
    await expect(adapter.describe('Big List')).rejects.toThrow('AttioAdapter: reading the lists of the workspace failed, so the types of its lists cannot be told: Attio Error: 503 (Service Unavailable): down');
  });
});

describe('a key that can never read the lists still reads, writes and checks every object (C1)', () => {
  const refused = 'Attio Error: 403 (Forbidden): the token lacks the list_configuration:read scope';
  function adapterRefusedLists() {
    const adapter = new AttioAdapter(testHost('team-c1'));
    const created: string[] = [];
    const listReads: number[] = [];
    const client = {
      listObjects: async () => [{ id: 'obj-companies', name: 'Companies', singular: 'Company', slug: 'companies' }],
      listLists: async () => {
        listReads.push(1);
        throw new Error(refused);
      },
      listAttributes: async () => [{ id: 'attr-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false, isUnique: true }],
      queryRecordsWithFilter: async () => [],
      createRecord: async ({ objectId }: { objectId: string }) => {
        created.push(objectId);
        return { id: { record_id: 'rec-acme' }, values: {}, web_url: 'https://app.attio.com/rec-acme' };
      },
    };
    Reflect.set(adapter, 'getApiClient', async () => client);
    return { adapter, created, listReads };
  }

  it('writes a company, its unique by search included', async () => {
    const { adapter, created } = adapterRefusedLists();
    const resolved = await adapter.resolveEntity({ recordType: 'Companies', candidates: [], constraints: { any: [{ all: [{ field: 'name' }] }] }, record: { name: 'Acme' } } as never);
    expect(resolved.candidates).toEqual([]);
    const written = await adapter.createRecord({ recordType: 'Companies', fields: { name: 'Acme' }, mutationContext: { source: { adapterType: 'attio' } } } as never);
    expect(written.externalId).toBe('rec-acme');
    expect(created).toEqual(['companies']);
  });

  it('describes every entry point a check asks for, with the list types left out', async () => {
    const { adapter } = adapterRefusedLists();
    const entries = await adapter.listEntryPoints();
    const names = entries.map((entry) => entry.displayName);
    expect(names).toContain('Companies');
    expect(names).not.toContain('List');
    expect(names).not.toContain('Companies List');
    for (const entry of entries) await expect(adapter.describe(entry.typeId)).resolves.not.toBeUndefined();
    const companies = await adapter.describe('Companies');
    expect(companies?.references.map((r) => r.fieldId)).not.toContain('Lists');
    const root = await adapter.edgesFrom(makeMetaPosition('attio'));
    expect(root?.descriptor.references.map((r) => r.fieldId)).toEqual(['Companies']);
  });

  it('fails a read or describe of a list type by name, with Attio’s reason, every time it is asked', async () => {
    const { adapter, listReads } = adapterRefusedLists();
    const reason = `AttioAdapter: reading the lists of the workspace failed, so the types of its lists cannot be told: ${refused}`;
    await expect(adapter.describe('Big List')).rejects.toThrow(reason);
    await expect(adapter.getRelated({ position: makeMetaPosition('attio'), fieldId: 'Big List', direction: 'outgoing' })).rejects.toThrow(reason);
    await expect(adapter.createRecord({ recordType: 'Big List', fields: {}, mutationContext: { source: { adapterType: 'attio' } } } as never)).rejects.toThrow(reason);
    const before = listReads.length;
    await expect(adapter.describe('Big List')).rejects.toThrow(reason);
    expect(listReads.length).toBeGreaterThan(before);
  });
});

describe('a write whose link to its parent record cannot be made (I6)', () => {
  it('fails by name, saying the record was written with its id and the link was not, so it is not written again', async () => {
    const adapter = new AttioAdapter(testHost('team-i6'));
    const created: string[] = [];
    const client = {
      listObjects: async () => [
        { id: 'obj-companies', name: 'Companies', singular: 'Company', slug: 'companies' },
        { id: 'obj-people', name: 'People', singular: 'Person', slug: 'people' },
      ],
      listLists: async () => [],
      listAttributes: async () => [{ id: 'attr-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false }],
      createRecord: async ({ objectId }: { objectId: string }) => {
        created.push(objectId);
        return { id: { record_id: 'rec-acme' }, values: {}, web_url: null };
      },
    };
    Reflect.set(adapter, 'getApiClient', async () => client);
    const failure = await adapter
      .createRecord({
        recordType: 'Companies',
        fields: { name: 'Acme' },
        parentLinks: [{ recordType: 'People', externalId: 'person-ada', edgeName: 'Mentor' }],
        mutationContext: { source: { adapterType: 'attio' } },
      } as never)
      .catch((error: unknown) => error);
    expect(created).toEqual(['companies']);
    expect(failure).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(String(failure)).toContain(
      'Attio created the record rec-acme, then failed: the link to its parent People record person-ada through "Mentor" was not made, because "Mentor" is a record reference on neither Companies nor People. The Companies record rec-acme exists without that link; writing it again would create a second one.',
    );
  });
});

describe('a read that fails part way fails by name rather than return part as the whole (I4)', () => {
  const down = () => Object.assign(new Error('Attio Error: 500 (Internal Server Error): down'), { status: 500 });
  const gone = () => Object.assign(new Error('Attio Error: 404 (Not Found): gone'), { status: 404 });
  const companies = { id: 'obj-companies', name: 'Companies', singular: 'Company', slug: 'companies' };
  const list = { id: 'list-deals', name: 'Deal Flow', parentObjectSlugs: ['companies'], apiSlug: 'deal_flow' };
  function adapterWhere(failure: () => Error) {
    const adapter = new AttioAdapter(testHost(`team-i4-${Math.random()}`));
    const client = {
      listObjects: async () => [companies],
      listLists: async () => [list],
      listAttributes: async () => [
        { id: 'attr-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false },
        { id: 'attr-team', name: 'Team', type: 'record-reference', apiSlug: 'team', isWritable: true, isRequired: false, isMulti: true },
      ],
      queryListEntriesForRecord: async () => {
        throw failure();
      },
      listFilesPage: async () => {
        throw failure();
      },
      getRecord: async () => {
        throw failure();
      },
    };
    Reflect.set(adapter, 'getApiClient', async () => client);
    return { adapter, client };
  }
  const acme = makeStablePosition({ adapterType: 'attio', recordType: 'Companies', recordId: 'rec-acme', data: {} });
  const call = (adapter: AttioAdapter, method: string, input: unknown) => Reflect.get(adapter, method).call(adapter, input);

  it('the entries of a record in a list, so "not in the list" is never answered for a failed read', async () => {
    const failed = adapterWhere(down);
    await expect(call(failed.adapter, 'getListEntriesForRecord', { record: acme, list })).rejects.toThrow(
      'AttioAdapter: reading the entries of the record rec-acme in the list "Deal Flow" failed, so whether it is in the list cannot be told: Attio Error: 500 (Internal Server Error): down',
    );
    await expect(call(adapterWhere(gone).adapter, 'getListEntriesForRecord', { record: acme, list })).resolves.toEqual([]);
  });

  it('the files of a record', async () => {
    await expect(call(adapterWhere(down).adapter, 'getFilesForRecord', acme)).rejects.toThrow(
      'AttioAdapter: reading the files of the record rec-acme failed, so its files cannot be told: Attio Error: 500 (Internal Server Error): down',
    );
  });

  it('the record a reference names', async () => {
    const position = makeStablePosition({ adapterType: 'attio', recordType: 'Companies', recordId: 'rec-acme', data: { team: [{ target_object: 'companies', target_record_id: 'rec-north' }] } });
    await expect(call(adapterWhere(down).adapter, 'getRecordReferenceTargets', { position, edgeId: 'team' })).rejects.toThrow(
      'AttioAdapter: reading the record rec-north that "team" names failed, so the records it reaches cannot be told: Attio Error: 500 (Internal Server Error): down',
    );
    await expect(call(adapterWhere(gone).adapter, 'getRecordReferenceTargets', { position, edgeId: 'team' })).resolves.toEqual([]);
  });

  it('the record a list entry sits on', async () => {
    const entry = makeStablePosition({ adapterType: 'attio', recordType: 'Deal Flow', recordId: 'entry-1', data: { parent_record_id: 'rec-acme', parent_object: 'companies' } });
    await expect(call(adapterWhere(down).adapter, 'getRecordForListEntry', { position: entry, targetObject: companies })).rejects.toThrow(
      'AttioAdapter: reading the Companies record rec-acme a list entry sits on failed: Attio Error: 500 (Internal Server Error): down',
    );
    await expect(call(adapterWhere(gone).adapter, 'getRecordForListEntry', { position: entry, targetObject: companies })).resolves.toEqual([]);
  });

  it('the record each entry of a walked list sits on', async () => {
    const walk = async (failure: () => Error) => {
      const { adapter, client } = adapterWhere(failure);
      const events: unknown[] = [];
      const entries = [{ entryId: 'entry-1', parentObjectId: 'companies', parentRecordId: 'rec-acme', entryValues: {} }];
      for await (const event of Reflect.get(adapter, 'hydrateListEntries').call(adapter, { listId: list.id, objectType: 'Companies', pipelineInputId: 'p', client }, entries)) events.push(event);
      return events;
    };
    await expect(walk(down)).rejects.toThrow(
      'AttioAdapter: reading the record rec-acme that the entry entry-1 of the list list-deals sits on failed: Attio Error: 500 (Internal Server Error): down',
    );
    await expect(walk(gone)).resolves.toEqual([]);
  });
});

describe('unique by on a list type (I5)', () => {
  it('fails the write by name, as not supported yet, rather than answer "no match" with no search', async () => {
    const adapter = new AttioAdapter(testHost('team-i5'));
    const client = {
      listObjects: async () => [{ id: 'obj-companies', name: 'Companies', singular: 'Company', slug: 'companies' }],
      listLists: async () => [{ id: 'list-deals', name: 'Deal Flow', parentObjectSlugs: ['companies'], apiSlug: 'deal_flow' }],
    };
    Reflect.set(adapter, 'getApiClient', async () => client);
    const failure = await adapter
      .resolveEntity({ recordType: 'Deal Flow', candidates: [], constraints: { any: [{ all: [{ field: 'stage' }] }] }, record: { stage: 'Lead' } } as never)
      .catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(WriteNotAppliedError);
    expect(String(failure)).toContain(
      'AttioAdapter: unique by on the list Deal Flow is not supported yet: the module cannot search a list\'s entries for one that already fits, so the write cannot tell whether it would create a second one. Nothing was written. Write the entry without unique by.',
    );
    await expect(adapter.resolveEntity({ recordType: 'Deal Flow', candidates: [], constraints: { any: [] }, record: {} } as never)).resolves.toEqual({ candidates: [] });
  });
});
