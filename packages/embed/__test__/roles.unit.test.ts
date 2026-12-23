// The engine's objects over a role component: what the models, judge, files and OCR roles answer, made the
// engine's own shapes. Each test drives them over a stub whose `call` answers what the test scripts and
// records what it was asked; no component is loaded here (the same objects over a loaded component are
// proven over the wire by the host tests).

import type { NodeRole, RoleComponent } from 'module-kit/component_role_host';
import { SlotRefused } from 'movement-engine/public/module-wire';
import type { FileRef } from 'engine-contracts';
import { PricedCallFailed, SpendMeter, isBudgetExhausted, metered, underSpendMeter } from 'movement-engine/public/models';

import { OLDER_KIT_CODE } from 'module-kit/component_imports';
import { HOST_FAMILIES_VERSION, tenantIdOf } from 'engine-contracts';
import { hostSegments } from 'movement-engine/public/host';
import { fileStoreOverRole, judgeOverRole, modelsOverRole, ocrOverRole } from '../roles';

type Asked = { method: string; params: Record<string, unknown> };

/** A role component that answers by `answer(method, params)` and keeps what it was asked. */
function stub(role: NodeRole, answer: (method: string, params: Record<string, unknown>) => unknown, methods: string[] = []): RoleComponent & { asked: Asked[] } {
  const asked: Asked[] = [];
  return {
    role,
    package: `${role}=@acme/${role}`,
    manifest: { protocolVersion: 2, protocolMinor: 0, name: `acme_${role}`, kind: 'core', slot: role, methods },
    asked,
    handle: async () => {
      throw new Error('the stub answers calls, not envelopes');
    },
    call: async (method, params) => {
      asked.push({ method, params });
      return answer(method, params);
    },
  };
}

const EXTRACTION = {
  system: 'Read the page.',
  blocks: [{ text: 'first ' }, { text: 'second', cacheBreakpoint: true as const }],
  label: 'extract.page',
  model: 'sonnet' as const,
  effort: 'high' as const,
  maxTokens: 4000,
};

const FENCED = '```json\n{"Name":"Acme"}\n```';
const SPENT = { inputTokens: 10, outputTokens: 5 };

/** What a priced call spent, as the meter a host serves it under counts it. */
async function underMeter<T>(call: () => Promise<T>): Promise<{ meter: SpendMeter; result: PromiseSettledResult<T> }> {
  const meter = new SpendMeter({ remainingMicrodollars: null });
  const [result] = await underSpendMeter(meter, () => Promise.allSettled([call()]));
  return { meter, result };
}

describe('modelsOverRole', () => {
  it('an extraction call reads the reply as JSON', async () => {
    const role = stub('models', () => ({ text: FENCED, usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] }));
    const { extractCall } = modelsOverRole(role);

    const answer = await extractCall.call(EXTRACTION);

    expect(answer).toEqual({
      parsedJson: { Name: 'Acme' },
      rawText: FENCED,
      usage: { inputTokens: 10, outputTokens: 5, cacheReadTokens: 0, cacheCreationTokens: 0 },
      cost: [{ source: 'model:claude-sonnet-5', microdollars: 7 }],
    });
    expect(role.asked).toEqual([
      {
        method: 'models.call',
        params: {
          label: 'extract.page',
          system: 'Read the page.',
          blocks: [{ text: 'first ' }, { text: 'second', cacheBreakpoint: true }],
          userMessage: 'first second',
          model: 'claude-sonnet-5',
          effort: 'high',
          maxTokens: 4000,
          maxContinuations: 5,
        },
      },
    ]);
  });

  it('passes on the continuations and the lowered effort the module reports', async () => {
    const role = stub('models', () => ({
      text: '{}',
      usage: SPENT,
      cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }],
      continuations: 2,
      effortSteppedDown: { from: 'high', to: 'medium' },
    }));

    const answer = await modelsOverRole(role).extractCall.call(EXTRACTION);

    expect(answer).toMatchObject({ continuations: 2, effortSteppedDown: { from: 'high', to: 'medium' } });
  });

  it('refuses tokens spent at no cost', async () => {
    const role = stub('models', () => ({ text: '{}', usage: SPENT, cost: [] }));

    await expect(modelsOverRole(role).extractCall.call(EXTRACTION)).rejects.toThrow(
      'models=@acme/models: models.call answered 15 tokens spent on claude-sonnet-5 and no cost: a priced call reports what it cost (docs/contracts/models-slot.md), and an answer the run\'s cost cap cannot count is refused',
    );
  });

  it('takes no cost from a model the module prices at nothing', async () => {
    const role = stub(
      'models',
      (method) => (method === 'models.prices' ? { prices: { 'claude-sonnet-5': { input: 0, output: 0 } } } : { text: '{}', usage: SPENT, cost: [] }),
      ['models.call', 'models.prices'],
    );

    await expect(modelsOverRole(role).extractCall.call(EXTRACTION)).resolves.toMatchObject({ parsedJson: {}, cost: [] });
  });

  it('reads the prices before it asks for the call, so a prices failure asks no vendor', async () => {
    const role = stub(
      'models',
      (method) => {
        if (method === 'models.prices') throw new SlotRefused(method, 'module_error', 'the price list is down');
        return { text: '{}', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] };
      },
      ['models.call', 'models.prices'],
    );

    await expect(modelsOverRole(role).extractCall.call(EXTRACTION)).rejects.toThrow('the price list is down');

    expect(role.asked.map(({ method }) => method)).toEqual(['models.prices']);
  });

  it('a truncated reply fails after its cost is charged to the meter', async () => {
    const role = stub('models', () => ({ text: '{"a":', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }], truncated: true, continuations: 1 }));

    const { meter, result } = await underMeter(() => modelsOverRole(role).extractCall.call(EXTRACTION));

    expect(result.status).toBe('rejected');
    expect(result.status === 'rejected' && String(result.reason.message)).toBe(
      "Extraction 'extract.page' produced no complete answer: the model hit the 4000-token output ceiling and was still truncated after 1 continuation (EXTRACTION_OUTPUT_BUDGET off).",
    );
    expect(meter.cost()).toEqual([{ source: 'model:claude-sonnet-5', microdollars: 7 }]);
  });

  it('under metered, a truncated reply fails the call with its own error and the cost it charged, for the host to answer the engine', async () => {
    const role = stub('models', () => ({ text: '{"a":', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }], truncated: true, continuations: 1 }));

    const failed = await metered({ ...EXTRACTION, budget: { remainingMicrodollars: null } }, (input) => modelsOverRole(role).extractCall.call(input)).catch((error: unknown) => error);

    expect(failed).toBeInstanceOf(PricedCallFailed);
    expect(failed).toMatchObject({ failure: { message: expect.stringContaining('still truncated') }, cost: [{ source: 'model:claude-sonnet-5', microdollars: 7 }] });
  });

  it('is refused before the call once the run has spent its budget', async () => {
    const role = stub('models', () => ({ text: '{}', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] }));
    const meter = new SpendMeter({ remainingMicrodollars: 0 });

    const refused = await underSpendMeter(meter, () => modelsOverRole(role).extractCall.call(EXTRACTION)).catch((error: unknown) => error);

    expect(isBudgetExhausted(refused)).toBe(true);
    expect(role.asked).toEqual([]);
  });

  it('a model call the judge asks is answered by the models role, and its cost is charged', async () => {
    const role = stub('models', () => ({ text: '{"index":1}', usage: SPENT, cost: [{ microdollars: 9, label: 'model:claude-sonnet-5' }] }));

    const { meter, result } = await underMeter(() =>
      modelsOverRole(role).asked({
        label: 'judge.arbitrate',
        system: 'Pick one.',
        userMessage: 'candidates',
        schema: { type: 'object' },
        toolName: 'pick',
        toolDescription: 'Pick the candidate',
      }),
    );

    expect(result.status === 'fulfilled' && result.value).toEqual({
      text: '{"index":1}',
      data: { index: 1 },
      usage: SPENT,
    });
    expect(result.status === 'fulfilled' && result.value).not.toHaveProperty('cost');
    expect(meter.cost()).toEqual([{ source: 'model:claude-sonnet-5', microdollars: 9 }]);
    expect(role.asked[0]?.params).toMatchObject({
      label: 'judge.arbitrate',
      userMessage: 'candidates',
      model: 'claude-sonnet-5',
      system: expect.stringContaining('Answer with one JSON value matching this JSON schema'),
    });
  });

  it('charges a cost line under the label the module gave it, with no model prefix added', async () => {
    const role = stub('models', () => ({ text: 'yes', usage: SPENT, cost: [{ microdollars: 9, label: 'acme/small' }] }));

    const { meter } = await underMeter(() => modelsOverRole(role).asked({ label: 'judge.arbitrate', system: 'Pick one.', userMessage: 'candidates' }));

    expect(meter.cost()).toEqual([{ source: 'acme/small', microdollars: 9 }]);
  });

  it('refuses a model call that spent tokens and reported no cost, as an extraction call is refused', async () => {
    const role = stub('models', () => ({ text: 'yes', usage: SPENT, cost: [] }));

    await expect(modelsOverRole(role).asked({ label: 'judge.arbitrate', system: 's', userMessage: 'u' })).rejects.toThrow('15 tokens spent on claude-sonnet-5 and no cost');
  });

  it('charges a reply that is still cut off, then fails the call', async () => {
    const role = stub('models', () => ({ text: '{"a":', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }], truncated: true, continuations: 5 }));

    const { meter, result } = await underMeter(() => modelsOverRole(role).asked({ label: 'judge.arbitrate', system: 's', userMessage: 'u' }));

    expect(result.status === 'rejected' && String(result.reason.message)).toContain('still truncated after 5 continuations');
    expect(meter.cost()).toEqual([{ source: 'model:claude-sonnet-5', microdollars: 7 }]);
  });

  it('asks for a chat model only, as the tool does', async () => {
    const role = stub('models', () => ({ text: 'yes', usage: SPENT, cost: [{ microdollars: 1, label: 'x' }] }));

    await expect(modelsOverRole(role).asked({ label: 'l', system: 's', userMessage: 'u', model: 'text-embedding-3-small' })).rejects.toThrow('is not a model a call names');
    expect(role.asked).toEqual([]);
  });

  it('a judge\'s model call with no schema answers its text and no data', async () => {
    const role = stub('models', () => ({ text: 'yes', usage: SPENT, cost: [{ microdollars: 9, label: 'model:claude-sonnet-5' }] }));

    const answer = await modelsOverRole(role).asked({ label: 'judge.arbitrate', system: 'Pick one.', userMessage: 'candidates' });

    expect(answer).not.toHaveProperty('data');
    expect(answer.text).toBe('yes');
  });
});

describe('judgeOverRole', () => {
  const QUESTION = {
    segmentId: 's1',
    budget: { remainingMicrodollars: null },
    asserted: { Name: 'Acme' },
    candidates: [
      { adapterType: 'crm', externalId: 'a', data: { Name: 'Acme Inc' } },
      { adapterType: 'crm', externalId: 'b', data: { Name: 'Acme' } },
    ],
    recordType: 'Company',
    constraints: { any: [{ all: [{ field: 'Name' }] }] },
    languageVersion: '0.18.0',
  };

  it('answers the candidate it picked, and its cost', async () => {
    const role = stub('judge', () => ({ index: 1, cost: [{ microdollars: 4, label: 'model:claude-sonnet-5' }] }));

    const answer = await judgeOverRole(role)(QUESTION);

    expect(answer).toEqual({ index: 1, cost: [{ source: 'model:claude-sonnet-5', microdollars: 4 }] });
    expect(role.asked).toEqual([
      {
        method: 'judge.arbitrate',
        params: { asserted: QUESTION.asserted, candidates: QUESTION.candidates, recordType: 'Company', constraints: QUESTION.constraints, languageVersion: '0.18.0' },
      },
    ]);
  });

  it('passes on why the judge could not judge', async () => {
    const role = stub('judge', () => ({ index: null, judgeUnavailable: 'the model call failed', cost: [] }));

    await expect(judgeOverRole(role)(QUESTION)).resolves.toEqual({ index: null, judgeUnavailable: 'the model call failed', cost: [] });
  });

  it('a judge that refuses is answered as one that could not judge', async () => {
    const role = stub('judge', () => {
      throw new SlotRefused('judge.arbitrate', 'module_error', 'the model is down');
    });

    const answer = await judgeOverRole(role)(QUESTION);

    expect(answer).toEqual({ index: null, judgeUnavailable: 'judge=@acme/judge: judge.arbitrate: the model is down', cost: [] });
  });

  it('a judge that answers outside its slot fails the call by its name', async () => {
    const role = stub('judge', () => ({ index: 'first' }));

    await expect(judgeOverRole(role)(QUESTION)).rejects.toThrow('judge=@acme/judge: judge.arbitrate answered outside the judge slot\'s shape');
  });

  it('answers the budget\'s refusal, with what the models it asked cost, when the run has spent its budget', async () => {
    const models = modelsOverRole(stub('models', () => ({ text: '{}', usage: SPENT, cost: [{ microdollars: 5, label: 'model:claude-sonnet-5' }] })));
    const judge = judgeOverRole({
      ...stub('judge', () => null),
      call: async () => {
        await models.asked({ label: 'one', system: 's', userMessage: 'u' });
        await models.asked({ label: 'two', system: 's', userMessage: 'u' });
        return { index: null };
      },
    });

    const answer = await judge({ ...QUESTION, budget: { remainingMicrodollars: 3 } });

    expect(answer).toMatchObject({ error: { kind: 'budget' }, cost: [{ source: 'model:claude-sonnet-5', microdollars: 5 }] });
  });
});

describe('fileStoreOverRole', () => {
  /** A files module that keeps what it is put under the key it is given. */
  function vault() {
    const kept = new Map<string, Buffer>();
    const role = stub('files', (method, params) => {
      const key = String(params['key']);
      switch (method) {
        case 'files.put':
          kept.set(key, Buffer.from(String(params['bytes']), 'base64'));
          return { key };
        case 'files.owns':
          return { owns: kept.has(key) };
        case 'files.open': {
          const bytes = kept.get(key);
          if (bytes === undefined) throw new SlotRefused(method, 'not_found', `no object ${key}`);
          return { key, bytes: bytes.toString('base64') };
        }
        case 'files.delete':
          kept.delete(key);
          return {};
        default:
          throw new Error(`unexpected ${method}`);
      }
    }, ['files.put', 'files.owns', 'files.open', 'files.delete']);
    return { role, kept };
  }

  const body = (...parts: string[]) =>
    (async function* () {
      for (const part of parts) yield new TextEncoder().encode(part);
    })();

  const drain = async (chunks: AsyncIterable<Uint8Array>) => {
    const parts: Buffer[] = [];
    for await (const chunk of chunks) parts.push(Buffer.from(chunk));
    return Buffer.concat(parts).toString();
  };

  it('a files role keeps a tenant\'s file and refuses another\'s', async () => {
    const { role, kept } = vault();
    const store = fileStoreOverRole(role);

    const file = await store.store({ tenant: 'team-a', name: 'report.txt', contentType: 'text/plain', body: body('hello ', 'world') });

    const source = file.source;
    if (source === undefined || !('store' in source)) throw new Error('the file names no stored document');
    expect(source.objectUri).toMatch(/^team-a\/[0-9a-f-]{36}\/report\.txt$/);
    expect(file).toMatchObject({ __brand: 'FileRef', name: 'report.txt', contentType: 'text/plain', size: 11 });
    expect(kept.get(source.objectUri)?.toString()).toBe('hello world');
    expect(await drain(await store.read({ tenant: 'team-a', file }))).toBe('hello world');
    await expect(store.read({ tenant: 'team-b', file })).rejects.toThrow(`no stored document ${source.objectUri}`);
    expect(role.asked.filter((asked) => asked.method === 'files.open')).toHaveLength(1);
  });

  it('refuses a file the module answers under another key', async () => {
    const role = stub('files', (method, params) => (method === 'files.put' ? { key: `${String(params['key'])}x` } : {}));

    await expect(fileStoreOverRole(role).store({ tenant: 't', name: 'a.txt', contentType: 'text/plain', body: body('x') })).rejects.toThrow(
      'files=@acme/files: files.put answered for the key',
    );
  });

  it('refuses a file over 16 MiB by the module\'s name, before the module is asked', async () => {
    const { role } = vault();
    const store = fileStoreOverRole(role);
    const big = (async function* () {
      yield new Uint8Array(16_777_216);
      yield new Uint8Array(1);
    })();

    await expect(store.store({ tenant: 't', name: 'big.bin', contentType: 'application/octet-stream', body: big })).rejects.toThrow(
      'big.bin is 16777217 bytes; a role module is sent at most 16777216 (LF_ROLE_FILE_MAX_BYTES)',
    );
    expect(role.asked).toEqual([]);
  });

  it('refuses a content type too long or holding a line break, in the tool\'s words, before the module is asked', async () => {
    const { role } = vault();
    const store = fileStoreOverRole(role);
    const put = (contentType: string) => store.store({ tenant: 't', name: 'a.txt', contentType, body: body('x') });

    await expect(put('t'.repeat(256))).rejects.toThrow('the content type of the file "a.txt" is at most 255 bytes; this one is 256');
    await expect(put('text/plain\nx')).rejects.toThrow('the content type of the file "a.txt" holds a control character, such as a line break');
    expect(role.asked).toEqual([]);
  });

  it('a file the module answers for another key, as bytes that are not base64, over the cap or of another size is refused', async () => {
    const stored = { __brand: 'FileRef' as const, name: 'a.txt', contentType: 'text/plain', size: 3 };
    const key = 't/00000000-0000-4000-8000-000000000000/a.txt';
    const file: FileRef = { ...stored, source: { store: 'document', objectUri: key } };
    const opening = (answer: unknown, limits?: { fileBytes: number }) =>
      fileStoreOverRole(stub('files', () => answer, ['files.open']), limits).read({ tenant: 't', file });

    await expect(opening({ key: 't/other/a.txt', bytes: 'AQID' })).rejects.toThrow(`files.open answered for the key t/other/a.txt, not the key it was asked for, ${key}`);
    await expect(opening({ key, bytes: '!!!!' })).rejects.toThrow('files.open: its bytes are not base64');
    await expect(opening({ key, bytes: 'AQID' }, { fileBytes: 2 })).rejects.toThrow(`${key} is 3 bytes; a role module is sent at most 2 (LF_ROLE_FILE_MAX_BYTES)`);
    await expect(opening({ key, bytes: 'AQIDBA==' })).rejects.toThrow(`answered 4 bytes for ${key}, which was stored as 3`);
  });

  it('a put the module answers for another key fails and asks the module to delete the file, whether or not it is there', async () => {
    const role = stub('files', (method) => {
      if (method === 'files.put') return { key: 'someone-else/x/a.txt' };
      throw new SlotRefused(method, 'not_found', 'already gone');
    }, ['files.put', 'files.delete']);

    await expect(fileStoreOverRole(role).store({ tenant: 't', name: 'a.txt', contentType: 'text/plain', body: body('x') })).rejects.toThrow('files.put answered for the key someone-else/x/a.txt');
    expect(role.asked.map(({ method }) => method)).toEqual(['files.put', 'files.delete']);
  });

  it('takes the byte limit from the host when it gives one', async () => {
    const { role } = vault();
    const store = fileStoreOverRole(role, { fileBytes: 4 });

    await expect(store.store({ tenant: 't', name: 'a.txt', contentType: 'text/plain', body: body('hello') })).rejects.toThrow(
      'a.txt is 5 bytes; a role module is sent at most 4 (LF_ROLE_FILE_MAX_BYTES)',
    );
  });

  it('keeps a file whose name holds a path under a plain name', async () => {
    const { role, kept } = vault();

    const file = await fileStoreOverRole(role).store({ tenant: 't', name: '../../etc/passwd', contentType: 'text/plain', body: body('x') });

    expect([...kept.keys()]).toHaveLength(1);
    expect([...kept.keys()][0]).toMatch(/^t\/[0-9a-f-]{36}\/\.\._\.\._etc_passwd$/);
    expect(file.name).toBe('../../etc/passwd');
  });

  it('refuses a tenant that is not one plain name', async () => {
    const { role } = vault();

    await expect(fileStoreOverRole(role).store({ tenant: 'a/b', name: 'x', contentType: 'text/plain', body: body('x') })).rejects.toThrow('the tenant "a/b" is not one plain name');
    expect(role.asked).toEqual([]);
  });

  it('refuses a file that names no stored document, and one that is another store\'s', async () => {
    const { role } = vault();
    const store = fileStoreOverRole(role);
    const adapters: FileRef = { __brand: 'FileRef', name: 'x', source: { adapterType: 'slack', handle: 'h' } };
    const elsewhere: FileRef = { __brand: 'FileRef', name: 'x', source: { store: 'document', objectUri: 'other/abc/x' } };

    await expect(store.read({ tenant: 't', file: adapters })).rejects.toThrow('this value names no file this host stores');
    await expect(store.read({ tenant: 't', file: elsewhere })).rejects.toThrow('no stored document other/abc/x');
    expect(role.asked).toEqual([]);
  });

  it('refuses an opened file that is not the size it was stored at', async () => {
    const { role, kept } = vault();
    const store = fileStoreOverRole(role);
    const file = await store.store({ tenant: 't', name: 'a.txt', contentType: 'text/plain', body: body('hello') });
    for (const key of kept.keys()) kept.set(key, Buffer.from('hello!'));

    await expect(store.read({ tenant: 't', file })).rejects.toThrow('answered 6 bytes');
  });

  it('refuses to remove a file, as the tool does for a file in a files module, and leaves it', async () => {
    const { role, kept } = vault();
    const store = fileStoreOverRole(role);
    const file = await store.store({ tenant: 't', name: 'a.txt', contentType: 'text/plain', body: body('x') });

    await expect(store.remove({ tenant: 't', file })).rejects.toThrow(`the files module has no delete yet, so the file ${file.source && 'objectUri' in file.source ? file.source.objectUri : ''} is left in it`);

    expect(kept.size).toBe(1);
    expect(role.asked.map(({ method }) => method)).not.toContain('files.delete');
  });

  it('a put that may have stored the file asks the module to delete it, then fails', async () => {
    const deleted: string[] = [];
    const role = stub('files', (method, params) => {
      if (method === 'files.put') throw new SlotRefused(method, 'may_have_stored', 'no answer');
      deleted.push(String(params['key']));
      return {};
    });

    await expect(fileStoreOverRole(role).store({ tenant: 't', name: 'a.txt', contentType: 'text/plain', body: body('x') })).rejects.toThrow('files=@acme/files: files.put: no answer');
    expect(deleted).toHaveLength(1);
    expect(deleted[0]).toMatch(/^t\/[0-9a-f-]{36}\/a\.txt$/);
  });
});

describe('ocrOverRole', () => {
  it('an ocr role answers text, pages and cost', async () => {
    const role = stub('ocr', () => ({ text: 'page one', pages: 1, cost: [{ microdollars: 3000, label: 'gemini/ocr' }] }));

    const read = await ocrOverRole(role).read({ bytes: new Uint8Array([1, 2, 3]), contentType: 'application/pdf', name: 'scan.pdf', label: 'file_text' });

    expect(read).toEqual({ text: 'page one', pages: 1, cost: [{ source: 'ocr:gemini/ocr', microdollars: 3000 }] });
    expect(role.asked).toEqual([
      { method: 'ocr.read', params: { bytes: 'AQID', contentType: 'application/pdf', name: 'scan.pdf', label: 'file_text' } },
    ]);
  });

  it('a read the module refuses fails by the module\'s name', async () => {
    const role = stub('ocr', () => {
      throw new SlotRefused('ocr.read', 'unsupported_type', 'not a type it reads');
    });

    await expect(ocrOverRole(role).read({ bytes: new Uint8Array([1]), contentType: 'text/csv', label: 'file_text' })).rejects.toThrow('ocr=@acme/ocr: ocr.read: not a type it reads');
  });

  it('an answer outside the slot fails by the module\'s name', async () => {
    const role = stub('ocr', () => ({ pages: 'one' }));

    await expect(ocrOverRole(role).read({ bytes: new Uint8Array([1]), contentType: 'application/pdf', label: 'file_text' })).rejects.toThrow(
      'ocr=@acme/ocr: ocr.read answered {"pages":"one"}, not { text, pages, cost }',
    );
  });

  const SCAN = { bytes: new Uint8Array([1, 2, 3]), contentType: 'application/pdf', name: 'scan.pdf', label: 'file_text' };

  it('is refused before the module is asked once the run has spent its budget', async () => {
    const role = stub('ocr', () => ({ text: 'x', pages: 1, cost: [{ microdollars: 1, label: 'gemini/ocr' }] }));
    const meter = new SpendMeter({ remainingMicrodollars: 0 });

    const refused = await underSpendMeter(meter, () => ocrOverRole(role).read(SCAN)).catch((error: unknown) => error);

    expect(isBudgetExhausted(refused)).toBe(true);
    expect(role.asked).toEqual([]);
  });

  it('refuses a file over the cap before one byte is sent', async () => {
    const role = stub('ocr', () => ({ text: 'x', pages: 1, cost: [{ microdollars: 1, label: 'gemini/ocr' }] }));

    await expect(ocrOverRole(role, { fileBytes: 2 }).read(SCAN)).rejects.toThrow('scan.pdf is 3 bytes; a role module is sent at most 2 (LF_ROLE_FILE_MAX_BYTES)');
    expect(role.asked).toEqual([]);
  });

  it('refuses pages read at no cost, as the tool does', async () => {
    const role = stub('ocr', () => ({ text: 'x', pages: 2, cost: [] }));

    await expect(ocrOverRole(role).read(SCAN)).rejects.toThrow(
      "ocr=@acme/ocr: ocr.read answered 2 pages read and no cost: a read reports what it cost (docs/contracts/ocr-slot.md), and an answer the run's cost cap cannot count is refused",
    );
  });

  it('takes no cost from a module that publishes a price of nothing per page', async () => {
    const role = stub('ocr', (method) => (method === 'ocr.prices' ? { perPage: 0 } : { text: 'x', pages: 2, cost: [] }), ['ocr.read', 'ocr.prices']);

    await expect(ocrOverRole(role).read(SCAN)).resolves.toEqual({ text: 'x', pages: 2, cost: [] });
  });

  it('refuses pages read at no cost from a module that publishes a price above nothing', async () => {
    const role = stub('ocr', (method) => (method === 'ocr.prices' ? { perPage: 0.01 } : { text: 'x', pages: 2, cost: [] }), ['ocr.read', 'ocr.prices']);

    await expect(ocrOverRole(role).read(SCAN)).rejects.toThrow('2 pages read and no cost');
  });

  it('charges what a refused read cost the vendor to the meter, then fails the read', async () => {
    const role = stub('ocr', () => {
      throw new SlotRefused('ocr.read', 'vendor_failed', 'the vendor timed out', { cost: [{ microdollars: 40, label: 'gemini/ocr' }] });
    });

    const { meter, result } = await underMeter(() => ocrOverRole(role).read(SCAN));

    expect(result.status === 'rejected' && String(result.reason.message)).toBe('ocr=@acme/ocr: ocr.read: the vendor timed out');
    expect(meter.cost()).toEqual([{ source: 'ocr:gemini/ocr', microdollars: 40 }]);
  });

  it('under metered, a refused read fails the call with its own error and the cost the vendor billed, for the host to answer the engine', async () => {
    const role = stub('ocr', () => {
      throw new SlotRefused('ocr.read', 'vendor_failed', 'the vendor timed out', { cost: [{ microdollars: 40, label: 'gemini/ocr' }] });
    });

    const failed = await metered({ ...EXTRACTION, budget: { remainingMicrodollars: null } }, (input) => ocrOverRole(role).read({ ...SCAN, label: input.label })).catch((error: unknown) => error);

    expect(failed).toBeInstanceOf(PricedCallFailed);
    expect(failed).toMatchObject({ failure: { message: 'ocr=@acme/ocr: ocr.read: the vendor timed out' }, cost: [{ source: 'ocr:gemini/ocr', microdollars: 40 }] });
  });

  describe('a read that cannot fit what the run has left', () => {
    const priced = () => stub('ocr', (method) => (method === 'ocr.prices' ? { perPage: 0.01 } : { text: 'x', pages: 1, cost: [{ microdollars: 10_000, label: 'gemini/ocr' }] }), ['ocr.read', 'ocr.prices']);

    it('is refused before the module reads when one page costs more than the run has left', async () => {
      const role = priced();

      const refused = await underSpendMeter(new SpendMeter({ remainingMicrodollars: 9_999 }), () => ocrOverRole(role).read(SCAN)).catch((error: unknown) => error);

      expect(isBudgetExhausted(refused)).toBe(true);
      expect(refused).toMatchObject({ message: "this run's cost budget is spent: the OCR read was refused before it started" });
      expect(role.asked.map(({ method }) => method)).toEqual(['ocr.prices']);
    });

    it('goes through when one page fits', async () => {
      const role = priced();

      const read = await underSpendMeter(new SpendMeter({ remainingMicrodollars: 10_000 }), () => ocrOverRole(role).read(SCAN));

      expect(read.pages).toBe(1);
      expect(role.asked.map(({ method }) => method)).toEqual(['ocr.prices', 'ocr.read']);
    });

    it('is not checked when the run has no budget', async () => {
      const role = priced();

      await underMeter(() => ocrOverRole(role).read(SCAN));

      expect(role.asked.map(({ method }) => method)).toEqual(['ocr.read']);
    });
  });

  it('charges nothing for a refusal whose cost is malformed, and says the module is at fault', async () => {
    const role = stub('ocr', () => {
      throw new SlotRefused('ocr.read', 'vendor_failed', 'the vendor timed out', { cost: [{ microdollars: -1, label: 'gemini/ocr' }] });
    });

    const { meter, result } = await underMeter(() => ocrOverRole(role).read(SCAN));

    expect(result.status === 'rejected' && String(result.reason.message)).toBe('ocr=@acme/ocr: ocr.read refused with a malformed cost: a line of negative microdollars');
    expect(meter.cost()).toEqual([]);
  });
});

describe('a role call refused because its module was built against an older kit', () => {
  const REMEDY = 'module "acme" was built against an older module-kit than this host runs (it read the base URL by import): rebuild it against this module-kit';
  const refusing = (role: NodeRole, methods: string[] = []) =>
    stub(
      role,
      (method) => {
        throw new SlotRefused(method, OLDER_KIT_CODE, REMEDY);
      },
      methods,
    );

  it('reaches the run with the remedy whole, on a models call, a file read and an OCR read', async () => {
    await expect(modelsOverRole(refusing('models')).extractCall.call(EXTRACTION)).rejects.toMatchObject({ message: REMEDY });
    const file: FileRef = { __brand: 'FileRef', name: 'a.txt', contentType: 'text/plain', size: 1, source: { store: 'document', objectUri: 't/00000000-0000-4000-8000-000000000000/a.txt' } };
    await expect(fileStoreOverRole(refusing('files')).read({ tenant: 't', file })).rejects.toMatchObject({ message: REMEDY });
    await expect(ocrOverRole(refusing('ocr')).read({ bytes: new Uint8Array([1]), contentType: 'image/png', label: 'file_text' })).rejects.toMatchObject({ message: REMEDY });
  });

  it('is the reason a judge gives for not judging', async () => {
    const answer = await judgeOverRole(refusing('judge'))({
      segmentId: 's1',
      budget: { remainingMicrodollars: null },
      asserted: {},
      candidates: [],
      recordType: 'Company',
      constraints: { any: [{ all: [{ field: 'Name' }] }] },
      languageVersion: '0.18.0',
    });

    expect(answer).toEqual({ index: null, judgeUnavailable: REMEDY, cost: [] });
  });
});

describe("a module's cost lines are read as the tool reads them", () => {
  const modelWith = (cost: unknown) => stub('models', () => ({ text: '{}', usage: SPENT, cost }));
  const QUESTION = {
    segmentId: 's1',
    budget: { remainingMicrodollars: null },
    asserted: {},
    candidates: [],
    recordType: 'Company',
    constraints: { any: [{ all: [{ field: 'Name' }] }] },
    languageVersion: '0.18.0',
  };

  it('rounds a fractional line', async () => {
    const answer = await modelsOverRole(modelWith([{ microdollars: 7.4, label: 'model:claude-sonnet-5' }])).extractCall.call(EXTRACTION);

    expect(answer.cost).toEqual([{ source: 'model:claude-sonnet-5', microdollars: 7 }]);
  });

  it('refuses a line over the most one line may be, saying so', async () => {
    const role = modelWith([{ microdollars: 1_000_000_000_001, label: 'model:claude-sonnet-5' }]);

    await expect(modelsOverRole(role).extractCall.call(EXTRACTION)).rejects.toThrow(
      'models=@acme/models: models.call answered a malformed cost: a line of more than 1000000000000 microdollars, the most one cost line may be',
    );
  });

  it('refuses a negative line, a line with no label, a cost that is no list', async () => {
    await expect(modelsOverRole(modelWith([{ microdollars: -1, label: 'a' }])).extractCall.call(EXTRACTION)).rejects.toThrow('a malformed cost: a line of negative microdollars');
    await expect(modelsOverRole(modelWith([{ microdollars: 1 }])).extractCall.call(EXTRACTION)).rejects.toThrow('a malformed cost: a line with no label');
    await expect(modelsOverRole(modelWith('free')).extractCall.call(EXTRACTION)).rejects.toThrow('a malformed cost: not a list of { microdollars, label } lines');
  });

  it('takes a cost that is not there as no cost, which a priced call is refused for', async () => {
    const role = stub('models', () => ({ text: '{}', usage: SPENT }));

    await expect(modelsOverRole(role).extractCall.call(EXTRACTION)).rejects.toThrow('15 tokens spent on claude-sonnet-5 and no cost');
  });

  it('answers a judge whose cost is malformed as one that could not judge, and does not throw', async () => {
    const role = stub('judge', () => ({ index: 1, cost: [{ microdollars: -5, label: 'model:claude-sonnet-5' }] }));

    await expect(judgeOverRole(role)(QUESTION)).resolves.toEqual({
      index: null,
      judgeUnavailable: 'judge=@acme/judge: judge.arbitrate answered a malformed cost: a line of negative microdollars',
      cost: [],
    });
  });
});

describe('the run a models module is told a call is for', () => {
  const SPENT_ONE = { text: '{}', usage: SPENT, cost: [{ microdollars: 5, label: 'model:claude-sonnet-5' }] };

  it('is sent with an extraction call that names it, and left out when none is named', async () => {
    const role = stub('models', () => SPENT_ONE);

    await modelsOverRole(role).extractCall.call({ ...EXTRACTION, runId: 'run-7' });
    await modelsOverRole(role).extractCall.call(EXTRACTION);

    expect(role.asked.map(({ params }) => params.runId)).toEqual(['run-7', undefined]);
    expect(role.asked[1]?.params).not.toHaveProperty('runId');
  });

  it("is the judgment's run for a model call a judge asks", async () => {
    const models = stub('models', () => SPENT_ONE);
    const asking = modelsOverRole(models);
    const judge = judgeOverRole({
      ...stub('judge', () => null),
      call: async () => {
        await asking.asked({ label: 'one', system: 's', userMessage: 'u' });
        return { index: null };
      },
    });
    const { segmentId } = await hostSegments.open({ hostFamiliesVersion: HOST_FAMILIES_VERSION, teamId: tenantIdOf('team-1'), languageVersion: '0.18.0', runId: 'run-9' });

    await judge({ segmentId, budget: { remainingMicrodollars: null }, asserted: {}, candidates: [], recordType: 'Company', constraints: { any: [{ all: [{ field: 'Name' }] }] }, languageVersion: '0.18.0' });
    await hostSegments.close({ segmentId });

    expect(models.asked[0]?.params).toMatchObject({ runId: 'run-9' });
  });
});
