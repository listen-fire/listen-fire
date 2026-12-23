// The files module's answers, through the slot envelope rules the component
// answers by, against a fake S3 that checks every signature: the signing
// against AWS's published examples, the key each method sends, each refusal,
// each setting, a put that was sent and not answered, and no secret in any
// failure.

import { PROTOCOL_VERSION } from 'engine-contracts';
import { MAY_HAVE_STORED_CODE } from '@listen-fire/module-kit/component/role_entry';
import { HOST_CALL_ENDED, HOST_CALL_PAST_DEADLINE } from '@listen-fire/module-kit/retry_fetch';
import { answerSlotRequest } from 'module-runtime/module_wire/slot_answer';

import { DEFAULT_CALL_BUDGET_MS, DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_TRIES, DEFAULT_REQUEST_TIMEOUT_MS, DEFAULT_RETRY_AFTER_CAP_MS, DEFAULT_RETRY_GROWTH, DEFAULT_RETRY_WAIT_MS, MANIFEST, checkInstall, filesAnswer, withoutSecrets, type Reaching } from '../s3';
import { authorization, encodedPath } from '../sigv4';
import { TEST_ACCESS_KEY_ID, TEST_BUCKET, TEST_REGION, TEST_SECRET_ACCESS_KEY, fakeS3, type FakeS3 } from './fake_s3';

const fakes: FakeS3[] = [];
afterEach(async () => {
  await Promise.all(fakes.splice(0).map((fake) => fake.close()));
});

async function store(): Promise<FakeS3> {
  const made = await fakeS3();
  fakes.push(made);
  return made;
}

const settings = (more: Record<string, unknown> = {}): Record<string, unknown> => ({
  bucket: TEST_BUCKET,
  region: TEST_REGION,
  access_key_id: TEST_ACCESS_KEY_ID,
  secret_access_key: TEST_SECRET_ACCESS_KEY,
  ...more,
});

/** Waits are recorded, not made: a test of tries does not wait the seconds a real store is given. */
function reaching(baseUrl: string | undefined, waits: number[] = []): Reaching {
  return { fetch: (url, init) => fetch(url, init), baseUrl, now: () => Date.now(), sleep: async (ms) => void waits.push(ms) };
}

async function ask(reach: Reaching, method: string, params: Record<string, unknown>, install: Record<string, unknown> = settings()) {
  const answered = await answerSlotRequest(MANIFEST, filesAnswer(() => reach), { protocolVersion: PROTOCOL_VERSION, method, params, settings: install });
  expect(answered.status).toBe(200);
  return answered.body;
}

function resultOf(body: unknown): unknown {
  expect(body).toMatchObject({ ok: true });
  return typeof body === 'object' && body !== null ? Reflect.get(body, 'result') : undefined;
}

function refusalOf(body: unknown): { code: string; message: string } {
  expect(body).toMatchObject({ ok: false });
  const error = typeof body === 'object' && body !== null ? Reflect.get(body, 'error') : undefined;
  return { code: String(Reflect.get(error, 'code')), message: String(Reflect.get(error, 'message')) };
}

const KEY = 'local/0b0f6f4e-0000-4000-8000-000000000001/made.txt';
const BYTES = Buffer.from('hello, bucket');
const put = (reach: Reaching, install?: Record<string, unknown>, more: Record<string, unknown> = {}) => ask(reach, 'files.put', { key: KEY, contentType: 'text/plain', bytes: BYTES.toString('base64'), ...more }, install);

describe('the signature', () => {
  // The worked examples of "Signature Calculations for the Authorization Header" in the S3 API reference, with its
  // example key pair and its date.
  const example = { accessKeyId: 'AKIAIOSFODNN7EXAMPLE', secretAccessKey: 'wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY', region: 'us-east-1', amzDate: '20130524T000000Z' };
  const EMPTY = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855';

  test('matches AWS\'s GET Object example, with a Range header', () => {
    const header = authorization({
      ...example,
      method: 'GET',
      path: '/test.txt',
      headers: { host: 'examplebucket.s3.amazonaws.com', range: 'bytes=0-9', 'x-amz-content-sha256': EMPTY, 'x-amz-date': example.amzDate },
      payloadHash: EMPTY,
    });
    expect(header).toBe('AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41');
  });

  test('matches AWS\'s GET Bucket Lifecycle example, with a query', () => {
    const header = authorization({
      ...example,
      method: 'GET',
      path: '/',
      query: [['lifecycle', '']],
      headers: { host: 'examplebucket.s3.amazonaws.com', 'x-amz-content-sha256': EMPTY, 'x-amz-date': example.amzDate },
      payloadHash: EMPTY,
    });
    expect(header).toContain('Signature=fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543');
  });

  test('matches AWS\'s List Objects example, whose query has two names to sort', () => {
    const header = authorization({
      ...example,
      method: 'GET',
      path: '/',
      query: [['prefix', 'J'], ['max-keys', '2']],
      headers: { host: 'examplebucket.s3.amazonaws.com', 'x-amz-content-sha256': EMPTY, 'x-amz-date': example.amzDate },
      payloadHash: EMPTY,
    });
    expect(header).toContain('Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7');
  });

  test('matches AWS\'s PUT Object example, whose key holds a character that is encoded', () => {
    const payloadHash = '44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072';
    expect(encodedPath('test$file.text')).toBe('test%24file.text');
    const header = authorization({
      ...example,
      method: 'PUT',
      path: `/${encodedPath('test$file.text')}`,
      headers: { date: 'Fri, 24 May 2013 00:00:00 GMT', host: 'examplebucket.s3.amazonaws.com', 'x-amz-content-sha256': payloadHash, 'x-amz-date': example.amzDate, 'x-amz-storage-class': 'REDUCED_REDUNDANCY' },
      payloadHash,
    });
    expect(header).toContain('Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd');
  });

  test('a name with a space, a plus and a non ASCII letter is encoded once, and the store accepts the signature', async () => {
    const fake = await store();
    const key = 'local/u/a b+c é.txt';
    expect(resultOf(await ask(reaching(fake.url), 'files.put', { key, contentType: 'text/plain', bytes: BYTES.toString('base64') }))).toEqual({ key });
    expect(fake.seen[0]).toMatchObject({ path: `/${TEST_BUCKET}/local/u/a%20b%2Bc%20%C3%A9.txt`, signed: true });
    expect([...fake.objects.keys()]).toEqual([key]);
  });
});

describe('the manifest', () => {
  test('is the files slot with its four methods, and the two keys secret', () => {
    expect(MANIFEST).toMatchObject({ name: '@lf/s3', slot: 'files', kind: 'core', methods: ['files.put', 'files.owns', 'files.open', 'files.delete'] });
    expect(MANIFEST.settings.map((setting) => [setting.name, setting.secret === true, setting.optional === true])).toEqual([
      ['bucket', false, false],
      ['region', false, false],
      ['access_key_id', true, false],
      ['secret_access_key', true, false],
      ['key_prefix', false, true],
      ['path_style', false, true],
      ['max_file_bytes', false, true],
      ['request_timeout_ms', false, true],
      ['max_tries', false, true],
      ['retry_wait_ms', false, true],
      ['retry_growth', false, true],
      ['retry_after_cap_ms', false, true],
      ['call_budget_ms', false, true],
    ]);
  });
});

describe('the four methods', () => {
  test('a put stores the bytes under the key the host handed over, signed, and answers that key', async () => {
    const fake = await store();
    expect(resultOf(await put(reaching(fake.url)))).toEqual({ key: KEY });
    expect(fake.seen).toHaveLength(1);
    expect(fake.seen[0]).toMatchObject({ method: 'PUT', path: `/${TEST_BUCKET}/${KEY}`, signed: true });
    expect(fake.seen[0].headers['content-type']).toBe('text/plain');
    expect(fake.objects.get(KEY)?.body.equals(BYTES)).toBe(true);
  });

  test('owns, open and delete ask for exactly that key; open gives the bytes back and delete leaves nothing', async () => {
    const fake = await store();
    const reach = reaching(fake.url);
    await put(reach);
    expect(resultOf(await ask(reach, 'files.owns', { key: KEY }))).toEqual({ owns: true });
    expect(resultOf(await ask(reach, 'files.owns', { key: 'local/other/x' }))).toEqual({ owns: false });
    expect(resultOf(await ask(reach, 'files.open', { key: KEY }))).toEqual({ key: KEY, bytes: BYTES.toString('base64') });
    expect(resultOf(await ask(reach, 'files.delete', { key: KEY }))).toBeNull();
    expect(fake.objects.size).toBe(0);
    expect(fake.seen.map((seen) => `${seen.method} ${seen.path} ${seen.signed}`)).toEqual([
      `PUT /${TEST_BUCKET}/${KEY} true`,
      `HEAD /${TEST_BUCKET}/${KEY} true`,
      `HEAD /${TEST_BUCKET}/local/other/x true`,
      `GET /${TEST_BUCKET}/${KEY} true`,
      `DELETE /${TEST_BUCKET}/${KEY} true`,
    ]);
  });

  test('an object that is not there is not_found on open, and a delete of it is done or not_found, as the store answers', async () => {
    const fake = await store();
    const reach = reaching(fake.url);
    expect(refusalOf(await ask(reach, 'files.open', { key: KEY })).code).toBe('not_found');
    expect(resultOf(await ask(reach, 'files.delete', { key: KEY }))).toBeNull();
    fake.failNext(404, '<Error><Code>NoSuchKey</Code><Message>The specified key does not exist.</Message></Error>');
    expect(refusalOf(await ask(reach, 'files.delete', { key: KEY })).code).toBe('not_found');
  });

  test('the key_prefix goes before the key, with one slash, and nothing else is added', async () => {
    const fake = await store();
    const reach = reaching(fake.url);
    await put(reach, settings({ key_prefix: '/team/files/' }));
    expect([...fake.objects.keys()]).toEqual([`team/files/${KEY}`]);
    expect(resultOf(await ask(reach, 'files.open', { key: KEY }, settings({ key_prefix: 'team/files' })))).toMatchObject({ key: KEY });
    expect(refusalOf(await ask(reach, 'files.open', { key: KEY })).code).toBe('not_found');
  });

  test('a method the role does not have is refused, and a method needs the settings read first', async () => {
    const fake = await store();
    expect(refusalOf(await ask(reaching(fake.url), 'files.list', { key: KEY })).code).toBe('method_not_implemented');
    expect(fake.seen).toHaveLength(0);
  });
});

describe('where it reaches', () => {
  const recorded = (urls: string[], headers: Array<Record<string, string>> = []): Reaching => ({
    fetch: async (url, init) => {
      urls.push(url);
      headers.push(init.headers);
      return { status: 200, headers: { get: () => null }, arrayBuffer: async () => new ArrayBuffer(0) };
    },
    baseUrl: undefined,
    now: () => Date.now(),
    sleep: async () => undefined,
  });

  test('AWS\'s own address holds the bucket in its host name, or in its path with path_style', async () => {
    const urls: string[] = [];
    await ask(recorded(urls), 'files.owns', { key: KEY });
    await ask(recorded(urls), 'files.owns', { key: KEY }, settings({ path_style: 'true' }));
    expect(urls).toEqual([`https://${TEST_BUCKET}.s3.${TEST_REGION}.amazonaws.com/${KEY}`, `https://s3.${TEST_REGION}.amazonaws.com/${TEST_BUCKET}/${KEY}`]);
  });

  test('the host header is signed and not set, and the redirect option is manual', async () => {
    const sent: Array<Record<string, string>> = [];
    await ask(recorded([], sent), 'files.owns', { key: KEY });
    expect(Object.keys(sent[0]).sort()).toEqual(['authorization', 'x-amz-content-sha256', 'x-amz-date']);
    expect(sent[0].authorization).toContain('SignedHeaders=host;x-amz-content-sha256;x-amz-date');
  });

  test('a base URL override is the store: its origin and path, then the bucket in the path', async () => {
    const urls: string[] = [];
    await ask({ ...recorded(urls), baseUrl: 'http://minio.local:9000/s3/' }, 'files.owns', { key: KEY });
    expect(urls).toEqual([`http://minio.local:9000/s3/${TEST_BUCKET}/${KEY}`]);
  });

  test('a redirect answer is not followed: a put that gets one is refused by name and stored nothing', async () => {
    const fake = await store();
    fake.failNext(301, '<Error><Code>PermanentRedirect</Code><Message>The bucket you are attempting to access must be addressed using the specified endpoint.</Message></Error>');
    const refused = refusalOf(await put(reaching(fake.url)));
    expect(refused.code).toBe('store_failed');
    expect(refused.message).toBe('the store answered a redirect (301), which this module does not follow: check the bucket, region and base_url_override settings');
    expect(fake.objects.size).toBe(0);
  });
});

describe('a key the module refuses', () => {
  // The host builds and checks every key; the module is the last hand before the store, so it checks too.
  const keys = ['a/../b', '../b', '/abs/olute', 'a//b', 'a/./b', 'a\u0000b', 'a\nb', 'a\u007fb', '', 'a/..'];
  test.each(keys)('%j is refused by name on every method and nothing is sent', async (key) => {
    const fake = await store();
    for (const method of ['files.put', 'files.owns', 'files.open', 'files.delete']) {
      const refused = refusalOf(await ask(reaching(fake.url), method, { key, contentType: 'text/plain', bytes: BYTES.toString('base64') }));
      expect(refused.code).toBe('bad_key');
      expect(refused.message).toContain('the module sends the store only the keys the host built');
    }
    expect(fake.seen).toHaveLength(0);
  });

  test('a name that only holds two dots is a key like any other', async () => {
    const fake = await store();
    expect(resultOf(await ask(reaching(fake.url), 'files.put', { key: 'local/u/report..v2.pdf', bytes: BYTES.toString('base64'), contentType: 'application/pdf' }))).toEqual({ key: 'local/u/report..v2.pdf' });
  });

  test('a key_prefix with a ".." part fails at connect by name', () => {
    expect(() => checkInstall(settings({ key_prefix: 'a/../b' }))).toThrow('the key_prefix setting holds a ".." part');
  });
});

describe('the settings', () => {
  test('a missing key pair, a missing bucket and a missing region fail by name, before any request', () => {
    expect(() => checkInstall(settings({ access_key_id: undefined }))).toThrow('files on S3 need access_key_id and secret_access_key; listen-fire 0.18 reads no AWS role from the machine');
    expect(() => checkInstall(settings({ secret_access_key: '' }))).toThrow('files on S3 need access_key_id and secret_access_key; listen-fire 0.18 reads no AWS role from the machine');
    expect(() => checkInstall(settings({ bucket: undefined }))).toThrow('files on S3 need the bucket setting, the bucket that holds the files');
    expect(() => checkInstall(settings({ region: ' ' }))).toThrow('files on S3 need the region setting');
  });

  test('an install with no setting at all is one not connected yet, and is not read', () => {
    expect(() => checkInstall({})).not.toThrow();
  });

  test('a bucket, a region and a path_style that cannot be read fail by name', () => {
    expect(() => checkInstall(settings({ bucket: 'Not A Bucket' }))).toThrow('the bucket setting is "Not A Bucket"');
    expect(() => checkInstall(settings({ region: 'eu west' }))).toThrow('the region setting is "eu west"');
    expect(() => checkInstall(settings({ path_style: 'yes' }))).toThrow('the path_style setting is "yes": write true or false');
  });

  test('every number has a default, and an override that is not a positive whole number fails by name and is never replaced', () => {
    expect(DEFAULT_MAX_FILE_BYTES).toBe(16_777_216);
    expect(DEFAULT_REQUEST_TIMEOUT_MS).toBe(100_000);
    expect(() => checkInstall(settings())).not.toThrow();
    expect([DEFAULT_MAX_TRIES, DEFAULT_RETRY_WAIT_MS, DEFAULT_RETRY_GROWTH, DEFAULT_RETRY_AFTER_CAP_MS, DEFAULT_CALL_BUDGET_MS]).toEqual([4, 1000, 4, 10_000, 100_000]);
    expect(() => checkInstall(settings({ max_file_bytes: '', request_timeout_ms: '' }))).not.toThrow();
    expect(() => checkInstall(settings({ max_file_bytes: '2048', request_timeout_ms: 5000, max_tries: '2', retry_wait_ms: 10, retry_growth: '2', retry_after_cap_ms: '50' }))).not.toThrow();
    for (const name of ['max_file_bytes', 'request_timeout_ms', 'max_tries', 'retry_wait_ms', 'retry_growth', 'retry_after_cap_ms', 'call_budget_ms']) {
      for (const bad of ['0', '-1', '1.5', 'many', '1e3x']) {
        expect(() => checkInstall(settings({ [name]: bad }))).toThrow(`the ${name} setting is "${bad}", which is not a positive whole number`);
      }
    }
  });

  test('max_file_bytes bounds a put before any request, and an open by the length the store announces', async () => {
    const fake = await store();
    const reach = reaching(fake.url);
    const small = settings({ max_file_bytes: '8' });
    expect(refusalOf(await put(reach, small)).message).toBe('the file is 13 bytes; this module stores at most 8 bytes of one file (the max_file_bytes setting)');
    expect(fake.seen).toHaveLength(0);
    await put(reach);
    expect(refusalOf(await ask(reach, 'files.open', { key: KEY }, small))).toEqual({ code: 'file_too_large', message: 'the object is 13 bytes; this module opens at most 8 bytes of one file (the max_file_bytes setting)' });
  });

  test('request_timeout_ms ends the wait for an answer\'s body too', async () => {
    const fake = await store();
    await put(reaching(fake.url));
    fake.holdBodies();
    const refused = refusalOf(await ask(reaching(fake.url), 'files.open', { key: KEY }, settings({ request_timeout_ms: '60' })));
    expect(refused.code).toBe('store_unreachable');
    expect(refused.message).toContain('no answer within the request_timeout_ms setting, 60 ms');
  });

  test('request_timeout_ms ends the wait for a store that does not answer', async () => {
    const fake = await store();
    fake.holdAnswers();
    const refused = refusalOf(await ask(reaching(fake.url), 'files.open', { key: KEY }, settings({ request_timeout_ms: '60' })));
    expect(refused.code).toBe('store_unreachable');
    expect(refused.message).toContain('no answer within the request_timeout_ms setting, 60 ms');
  });
});

describe('a request the host says belongs to a call that is over', () => {
  test.each([HOST_CALL_PAST_DEADLINE, HOST_CALL_ENDED])('is not tried again, and a put is still answered may_have_stored: %s', async (hostSays) => {
    const waits: number[] = [];
    let asked = 0;
    const reach: Reaching = {
      ...reaching(undefined, waits),
      fetch: async () => {
        asked += 1;
        throw new Error(hostSays);
      },
    };
    const refused = refusalOf(await put(reach));
    expect(refused.code).toBe(MAY_HAVE_STORED_CODE);
    expect([asked, waits]).toEqual([1, []]);
    asked = 0;
    expect(refusalOf(await ask(reach, 'files.open', { key: KEY })).code).toBe('store_unreachable');
    expect([asked, waits]).toEqual([1, []]);
  });
});

describe('a put the store may have kept', () => {
  test('a cut connection after the store kept the object is answered may_have_stored', async () => {
    const fake = await store();
    fake.dropNextPutAnswer();
    const refused = refusalOf(await put(reaching(fake.url), settings({ max_tries: '1' })));
    expect(refused.code).toBe(MAY_HAVE_STORED_CODE);
    expect(refused.message).toContain('was sent to the store and was not answered');
    expect(fake.objects.has(KEY)).toBe(true);
  });

  test('a put the store never answers in time is answered the same', async () => {
    const fake = await store();
    fake.holdAnswers();
    expect(refusalOf(await put(reaching(fake.url), settings({ request_timeout_ms: '60' }))).code).toBe(MAY_HAVE_STORED_CODE);
  });

  test('a refused connection is answered the same: the module cannot tell it from one cut after sending', async () => {
    expect(refusalOf(await put(reaching('http://127.0.0.1:1'))).code).toBe(MAY_HAVE_STORED_CODE);
  });

  test.each([500, 503])('a put the store answered %i is answered may_have_stored: S3 may keep the object and still answer it', async (status) => {
    const fake = await store();
    fake.failNext(status, '<Error><Code>InternalError</Code><Message>We encountered an internal error.</Message></Error>');
    expect(refusalOf(await put(reaching(fake.url), settings({ max_tries: '1' })))).toEqual({ code: MAY_HAVE_STORED_CODE, message: `the store answered ${status} (InternalError): We encountered an internal error.` });
  });

  test('a put the store answered 4xx, and a put refused before it was sent, are ordinary refusals', async () => {
    const fake = await store();
    fake.failNext(400, '<Error><Code>InvalidArgument</Code><Message>No.</Message></Error>');
    expect(refusalOf(await put(reaching(fake.url)))).toEqual({ code: 'store_failed', message: 'the store answered 400 (InvalidArgument): No.' });
    expect(refusalOf(await put(reaching(fake.url), settings({ max_file_bytes: '2' }))).code).toBe('file_too_large');
  });

  test('a content type that cannot be a header is an ordinary refusal, and the store is sent nothing', async () => {
    const fake = await store();
    const refused = refusalOf(await put(reaching(fake.url), undefined, { contentType: 'text/plain\r\nx-amz-acl: public-read' }));
    expect(refused.code).toBe('bad_request');
    expect(refused.message).toContain('content-type');
    expect(fake.seen).toHaveLength(0);
  });

  test('a base_url_override that holds user info is an ordinary refusal, and nothing is sent', async () => {
    const fake = await store();
    const refused = refusalOf(await put(reaching(fake.url.replace('://', '://someone:hunter2@'))));
    expect(refused.code).toBe('bad_setting');
    expect(refused.message).not.toContain('hunter2');
    expect(fake.seen).toHaveLength(0);
  });

  test('a read, an owns and a delete that get no answer are ordinary refusals the host may retry', async () => {
    const fake = await store();
    fake.holdAnswers();
    for (const method of ['files.owns', 'files.open', 'files.delete']) {
      expect(refusalOf(await ask(reaching(fake.url), method, { key: KEY }, settings({ request_timeout_ms: '50' }))).code).toBe('store_unreachable');
    }
  });
});

describe('the secrets', () => {
  test('a request signed with another secret is refused by the store, by name', async () => {
    const fake = await store();
    const refused = refusalOf(await put(reaching(fake.url), settings({ secret_access_key: 'another/Secret+Key/not/the/stores/0000' })));
    expect(refused).toEqual({ code: 'store_failed', message: 'the store answered 403 (SignatureDoesNotMatch): The request signature we calculated does not match the signature you provided.: check access_key_id, secret_access_key, region and the bucket\'s policy' });
    expect(fake.seen[0].signed).toBe(false);
    expect(fake.objects.size).toBe(0);
  });

  test('neither the secret nor the access key id is in a failure text, though the store sends them back', async () => {
    const fake = await store();
    const install = settings();
    for (const method of ['files.put', 'files.owns', 'files.open', 'files.delete']) {
      fake.failNext(403, `<Error><Code>AccessDenied</Code><Message>Denied for ${TEST_ACCESS_KEY_ID} with ${TEST_SECRET_ACCESS_KEY}</Message></Error>`);
      const text = JSON.stringify(await ask(reaching(fake.url), method, { key: KEY, contentType: 'text/plain', bytes: BYTES.toString('base64') }, install));
      if (method !== 'files.owns') expect(text).toContain('AccessDenied');
      expect(text).not.toContain(TEST_SECRET_ACCESS_KEY);
      expect(text).not.toContain(TEST_ACCESS_KEY_ID);
      for (let at = 0; at + 6 <= TEST_SECRET_ACCESS_KEY.length; at += 1) expect(text).not.toContain(TEST_SECRET_ACCESS_KEY.slice(at, at + 6));
    }
  });

  test('a setting that is wrong never repeats a secret either', () => {
    expect(() => checkInstall(settings({ bucket: TEST_SECRET_ACCESS_KEY }))).toThrow(expect.objectContaining({ message: expect.not.stringContaining(TEST_SECRET_ACCESS_KEY.slice(0, 12)) }));
  });

  test('no signature header and no request the module made holds the secret', async () => {
    const fake = await store();
    await put(reaching(fake.url));
    expect(JSON.stringify(fake.seen.map((seen) => seen.headers))).not.toContain(TEST_SECRET_ACCESS_KEY);
    expect(withoutSecrets('a secret abcdefgh here', ['xxabcdefghxx'])).toBe('a secret [a secret setting] here');
  });
});

describe('a refusal of the keys', () => {
  test.each([401, 403])('a store that answers %i points at the key pair, the region and the bucket\'s policy', async (status) => {
    const fake = await store();
    fake.failNext(status, '<Error><Code>AccessDenied</Code><Message>Access Denied</Message></Error>');
    const refused = refusalOf(await ask(reaching(fake.url), 'files.open', { key: KEY }));
    expect(refused.code).toBe('store_failed');
    expect(refused.message).toBe(`the store answered ${status} (AccessDenied): Access Denied: check access_key_id, secret_access_key, region and the bucket's policy`);
  });
});

describe('a request tried again', () => {
  const FAULT = '<Error><Code>SlowDown</Code><Message>Please reduce your request rate.</Message></Error>';

  test.each([429, 503])('a put answered %i once is sent again with the same key and the same bytes, signed afresh, and is stored', async (status) => {
    const fake = await store();
    fake.failNext(status, FAULT);
    const waits: number[] = [];
    expect(resultOf(await put(reaching(fake.url, waits)))).toEqual({ key: KEY });
    expect(fake.seen).toHaveLength(2);
    expect(fake.seen.map((request) => request.method)).toEqual(['PUT', 'PUT']);
    expect(fake.seen.map((request) => request.path)).toEqual([fake.seen[0].path, fake.seen[0].path]);
    expect(fake.seen.map((request) => request.body.toString())).toEqual([BYTES.toString(), BYTES.toString()]);
    expect(fake.objects.get(KEY)?.body.toString()).toBe(BYTES.toString());
    expect(waits).toEqual([DEFAULT_RETRY_WAIT_MS]);
  });

  test('a put whose answer was lost is sent again with its bytes', async () => {
    const fake = await store();
    fake.dropNextPutAnswer();
    expect(resultOf(await put(reaching(fake.url)))).toEqual({ key: KEY });
    expect(fake.seen.map((request) => request.body.toString())).toEqual([BYTES.toString(), BYTES.toString()]);
  });

  test('a put the store never lets through is tried the bounded number of times and answers may_have_stored', async () => {
    const waits: number[] = [];
    const urls: string[] = [];
    const bodies: number[] = [];
    const reach: Reaching = {
      fetch: async (url, init) => {
        urls.push(url);
        bodies.push(init.body?.length ?? 0);
        return { status: 503, headers: { get: () => null }, arrayBuffer: async () => new ArrayBuffer(0) };
      },
      baseUrl: undefined,
      now: () => Date.now(),
      sleep: async (ms) => void waits.push(ms),
    };
    expect(refusalOf(await put(reach)).code).toBe(MAY_HAVE_STORED_CODE);
    expect(urls).toHaveLength(DEFAULT_MAX_TRIES);
    expect(bodies).toEqual(new Array(DEFAULT_MAX_TRIES).fill(BYTES.length));
    expect(waits).toEqual([1000, 4000, 16000]);
  });

  test('a put answered 429 on every try is an ordinary refusal, but one answered 503 first is not', async () => {
    const answers = (statuses: number[]): Reaching => {
      const left = [...statuses];
      return { ...reaching(undefined), fetch: async () => ({ status: left.shift() ?? 200, headers: { get: () => null }, arrayBuffer: async () => new ArrayBuffer(0) }), baseUrl: 'http://127.0.0.1:1' };
    };
    expect(refusalOf(await put(answers([429, 429, 429, 429])))).toMatchObject({ code: 'store_failed' });
    expect(refusalOf(await put(answers([503, 429, 429, 429])))).toMatchObject({ code: MAY_HAVE_STORED_CODE });
    expect(refusalOf(await put(answers([429, 429, 429, 403])))).toMatchObject({ code: 'store_failed' });
  });

  test('a status under 500 other than 429 is final at once', async () => {
    const fake = await store();
    fake.failNext(400, '<Error><Code>InvalidArgument</Code><Message>No.</Message></Error>');
    expect(refusalOf(await put(reaching(fake.url))).code).toBe('store_failed');
    expect(fake.seen).toHaveLength(1);
  });

  test('an open answered 429 once is sent again and answers the bytes; an open that never gets through is refused after the bounded tries', async () => {
    const fake = await store();
    await put(reaching(fake.url));
    fake.failNext(429, FAULT);
    expect(resultOf(await ask(reaching(fake.url), 'files.open', { key: KEY }))).toEqual({ key: KEY, bytes: BYTES.toString('base64') });
    let tries = 0;
    const failing: Reaching = { ...reaching(fake.url), fetch: async () => { tries += 1; throw new Error('connection refused'); } };
    expect(refusalOf(await ask(failing, 'files.open', { key: KEY })).code).toBe('store_unreachable');
    expect(tries).toBe(DEFAULT_MAX_TRIES);
  });

  test('a Retry-After of whole seconds is waited out up to the cap; anything else gets the growing wait', async () => {
    const waits: number[] = [];
    const answers = [{ status: 429, after: '2' }, { status: 429, after: '3600' }, { status: 429, after: 'Wed, 21 Oct 2026 07:28:00 GMT' }, { status: 200, after: null }];
    const reach: Reaching = {
      fetch: async () => {
        const next = answers.shift();
        return { status: next?.status ?? 200, headers: { get: (name) => (name === 'retry-after' ? next?.after ?? null : null) }, arrayBuffer: async () => new ArrayBuffer(0) };
      },
      baseUrl: undefined,
      now: () => Date.now(),
      sleep: async (ms) => void waits.push(ms),
    };
    await put(reach);
    expect(waits).toEqual([2000, DEFAULT_RETRY_AFTER_CAP_MS, DEFAULT_RETRY_WAIT_MS * DEFAULT_RETRY_GROWTH ** 2]);
  });

  test('the settings change the tries and the waits', async () => {
    const waits: number[] = [];
    const tries: number[] = [];
    const reach: Reaching = {
      fetch: async () => {
        tries.push(1);
        return { status: 500, headers: { get: () => null }, arrayBuffer: async () => new ArrayBuffer(0) };
      },
      baseUrl: undefined,
      now: () => Date.now(),
      sleep: async (ms) => void waits.push(ms),
    };
    await put(reach, settings({ max_tries: '3', retry_wait_ms: '10', retry_growth: '2' }));
    expect(tries).toHaveLength(3);
    expect(waits).toEqual([10, 20]);
    tries.length = 0;
    await put(reach, settings({ max_tries: '1' }));
    expect(tries).toHaveLength(1);
  });
});

describe('the whole of one call is bounded', () => {
  /** A clock that moves only when a wait is made or a request is said to have lasted. */
  function clocked(answer: (elapse: (ms: number) => void, tried: number) => Promise<{ status: number; after?: string }>) {
    let clock = 1_800_000_000_000;
    const waits: number[] = [];
    let tries = 0;
    const reach: Reaching = {
      fetch: async () => {
        tries += 1;
        const reply = await answer((ms) => void (clock += ms), tries);
        return { status: reply.status, headers: { get: (name) => (name === 'retry-after' ? reply.after ?? null : null) }, arrayBuffer: async () => new ArrayBuffer(0) };
      },
      baseUrl: undefined,
      now: () => clock,
      sleep: async (ms) => {
        waits.push(ms);
        clock += ms;
      },
    };
    return { reach, waits, tries: () => tries };
  }

  test('a store that never answers: may_have_stored before the budget, with fewer than max_tries tries', async () => {
    const run = clocked(async (elapse) => {
      elapse(60);
      return new Promise<never>(() => undefined);
    });
    const refused = refusalOf(await put(run.reach, settings({ request_timeout_ms: '60', retry_wait_ms: '50', retry_growth: '2', call_budget_ms: '200' })));
    expect(refused.code).toBe(MAY_HAVE_STORED_CODE);
    expect(run.tries()).toBe(2);
    expect(run.waits).toEqual([50]);
    expect(refused.message).toContain('the call_budget_ms setting, 200 ms, was reached after 2 tries');
  });

  test('a store that answers 429 with a long Retry-After: an ordinary refusal that names the budget', async () => {
    const run = clocked(async () => ({ status: 429, after: '3600' }));
    const refused = refusalOf(await put(run.reach, settings({ request_timeout_ms: '1000', call_budget_ms: '5000', retry_after_cap_ms: '60000' })));
    expect(refused.code).toBe('store_failed');
    expect(refused.message).toContain('the call_budget_ms setting, 5000 ms, was reached after 1 try');
    expect(run.tries()).toBe(1);
    expect(run.waits).toEqual([]);
  });

  test('a try is cut at what is left of the budget', async () => {
    const run = clocked(async (elapse, tried) => {
      if (tried === 1) return { status: 503 };
      elapse(0);
      return new Promise<never>(() => undefined);
    });
    const refused = refusalOf(await put(run.reach, settings({ request_timeout_ms: '5000', retry_wait_ms: '4000', call_budget_ms: '5100', max_tries: '3' })));
    expect(refused.code).toBe(MAY_HAVE_STORED_CODE);
    expect(refused.message).toContain('no answer within the call_budget_ms setting, 1100 ms');
    expect(run.tries()).toBe(2);
  });

  test('the default budget lets a store that fails every time make all its tries, waiting 1, 4 and 16 seconds', async () => {
    const run = clocked(async () => ({ status: 503 }));
    expect(refusalOf(await put(run.reach)).code).toBe(MAY_HAVE_STORED_CODE);
    expect(run.tries()).toBe(DEFAULT_MAX_TRIES);
    expect(run.waits).toEqual([1000, 4000, 16000]);
  });

  test('a request timeout over the budget, and a budget that is not positive, are refused at install by name', () => {
    expect(() => checkInstall(settings({ request_timeout_ms: '6000', call_budget_ms: '5000' }))).toThrow('the request_timeout_ms setting (6000) is more than the call_budget_ms setting (5000)');
    expect(() => checkInstall(settings({ request_timeout_ms: '200000' }))).toThrow('the call_budget_ms setting (100000)');
    expect(() => checkInstall(settings({ call_budget_ms: '0' }))).toThrow('the call_budget_ms setting is "0", which is not a positive whole number');
    expect(() => checkInstall(settings({ call_budget_ms: '-5' }))).toThrow('the call_budget_ms setting is "-5"');
    expect(() => checkInstall(settings({ request_timeout_ms: '5000', call_budget_ms: '5000' }))).not.toThrow();
  });
});
