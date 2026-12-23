// The files role's four methods over an S3 compatible store's REST API
// (docs/contracts/files-slot.md, "an installed module"): `files.put`,
// `files.owns`, `files.open` and `files.delete`, each on the key the host
// hands over and nothing else. The module never builds a key from a tenant or
// a name, never lists, and never follows a redirect. Each request is signed
// with AWS Signature Version 4 under the connection's own access key.

import type { WireModuleSettingShape } from 'engine-contracts/protocol';
import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { fromBase64, sha256, toBase64, toHex } from '@listen-fire/module-kit/hashing';
import { SlotRefusal, type SlotAnswer, type SlotContext } from 'module-runtime/module_wire/slot_answer';
import { MAY_HAVE_STORED_CODE } from '@listen-fire/module-kit/component/role_entry';
import { endedByHost } from '@listen-fire/module-kit/retry_fetch';

import { authorization, encodedPath } from './sigv4';

/** The most bytes of one file put or opened: the host's own cap (`LF_ROLE_FILE_MAX_BYTES`) by default (`max_file_bytes`). */
export const DEFAULT_MAX_FILE_BYTES = 16_777_216;
/** How long one request to the store may take before the module stops waiting; under the host's 120 s for a files call (`request_timeout_ms`). */
export const DEFAULT_REQUEST_TIMEOUT_MS = 100_000;
/** Tries of one request in all (`max_tries`): the same number as the models modules' `retry.attempts`. */
export const DEFAULT_MAX_TRIES = 4;
/** The wait before the second try (`retry_wait_ms`), as the models modules' `retry.initialDelayMs`. */
export const DEFAULT_RETRY_WAIT_MS = 1_000;
/** What each wait is multiplied by after the first (`retry_growth`), as the models modules' `retry.multiple`. */
export const DEFAULT_RETRY_GROWTH = 4;
/** The longest one call may take from its first request to its answer, tries and waits together (`call_budget_ms`); under the host's 120 s for a files call, so the module answers before the host gives up. */
export const DEFAULT_CALL_BUDGET_MS = 100_000;
/** The longest a `Retry-After` is waited out (`retry_after_cap_ms`): three waits at the cap stay under the kit's 60 seconds for a store that fails every time. */
export const DEFAULT_RETRY_AFTER_CAP_MS = 10_000;

export const MANIFEST: WireSlotManifestShape & { settings: WireModuleSettingShape[] } = {
  protocolVersion: 2,
  name: '@lf/s3',
  kind: 'core',
  slot: 'files',
  methods: ['files.put', 'files.owns', 'files.open', 'files.delete'],
  settings: [
    { name: 'bucket', label: 'The bucket that holds the files' },
    { name: 'region', label: 'The bucket\'s region, such as eu-west-1; requests are signed for it' },
    { name: 'access_key_id', label: 'The access key id the requests are signed with', secret: true },
    { name: 'secret_access_key', label: 'The secret access key the requests are signed with', secret: true },
    { name: 'key_prefix', label: 'A folder in the bucket that every object goes under (default: the bucket\'s top)', optional: true },
    { name: 'path_style', label: 'true to put the bucket in the address path (MinIO, a bare address) instead of its host name (default false); a base_url_override always uses the path', optional: true },
    { name: 'max_file_bytes', label: `The most bytes of one file put or opened (default ${DEFAULT_MAX_FILE_BYTES})`, optional: true },
    { name: 'request_timeout_ms', label: `How many milliseconds one request to the store may take (default ${DEFAULT_REQUEST_TIMEOUT_MS})`, optional: true },
    { name: 'max_tries', label: `How many times in all a request is tried when the store answers 429 or 500 and over, or does not answer (default ${DEFAULT_MAX_TRIES}; 1 tries once)`, optional: true },
    { name: 'retry_wait_ms', label: `How many milliseconds to wait before the second try when the store gave no Retry-After (default ${DEFAULT_RETRY_WAIT_MS})`, optional: true },
    { name: 'retry_growth', label: `What each wait is multiplied by after the first (default ${DEFAULT_RETRY_GROWTH})`, optional: true },
    { name: 'retry_after_cap_ms', label: `The longest a Retry-After from the store is waited out, in milliseconds (default ${DEFAULT_RETRY_AFTER_CAP_MS})`, optional: true },
    { name: 'call_budget_ms', label: `The longest one call may take from its first request to its answer, tries and waits together, in milliseconds; at least request_timeout_ms (default ${DEFAULT_CALL_BUDGET_MS})`, optional: true },
  ],
};

// ── The connection's settings ───────────────────────────────────────────────

function text(settings: Record<string, unknown>, name: string): string | undefined {
  const value = settings[name];
  return typeof value === 'string' && value.trim() !== '' ? value.trim() : undefined;
}

/** A number setting: its default when the install leaves it out, else a positive whole number or a refusal by name. */
function whole(settings: Record<string, unknown>, name: string, fallback: number): number {
  const value = settings[name];
  if (value === undefined || value === null || (typeof value === 'string' && value.trim() === '')) return fallback;
  const number = typeof value === 'string' ? Number(value.trim()) : value;
  if (typeof number !== 'number' || !Number.isSafeInteger(number) || number < 1) {
    throw new SlotRefusal('bad_setting', `the ${name} setting is ${JSON.stringify(value)}, which is not a positive whole number: write it like ${fallback}, or leave it out for the default`);
  }
  return number;
}

interface Install {
  bucket: string;
  region: string;
  /** Empty, or a folder path ending in `/`. */
  prefix: string;
  pathStyle: boolean;
  accessKeyId: string;
  secretAccessKey: string;
  maxFileBytes: number;
  requestTimeoutMs: number;
  maxTries: number;
  retryWaitMs: number;
  retryGrowth: number;
  retryAfterCapMs: number;
  callBudgetMs: number;
}

const BUCKET = /^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$/;
const REGION = /^[a-z0-9][a-z0-9-]*$/;

function required(settings: Record<string, unknown>, name: string, what: string): string {
  const value = text(settings, name);
  if (value === undefined) throw new SlotRefusal('missing_setting', `files on S3 need the ${name} setting, ${what}`);
  return value;
}

function readInstall(settings: Record<string, unknown>): Install {
  const bucket = required(settings, 'bucket', 'the bucket that holds the files');
  if (!BUCKET.test(bucket)) throw new SlotRefusal('bad_setting', `the bucket setting is ${JSON.stringify(bucket)}, which is not a bucket name (3 to 63 lower case letters, digits, dots and hyphens)`);
  const region = required(settings, 'region', 'the bucket\'s region, such as eu-west-1');
  if (!REGION.test(region)) throw new SlotRefusal('bad_setting', `the region setting is ${JSON.stringify(region)}, which is not a region name such as eu-west-1`);
  const accessKeyId = text(settings, 'access_key_id');
  const secretAccessKey = text(settings, 'secret_access_key');
  if (accessKeyId === undefined || secretAccessKey === undefined) {
    throw new SlotRefusal('missing_setting', 'files on S3 need access_key_id and secret_access_key; listen-fire 0.18 reads no AWS role from the machine');
  }
  const style = text(settings, 'path_style')?.toLowerCase();
  if (style !== undefined && style !== 'true' && style !== 'false') {
    throw new SlotRefusal('bad_setting', `the path_style setting is ${JSON.stringify(settings.path_style)}: write true or false, or leave it out for false`);
  }
  const folder = (text(settings, 'key_prefix') ?? '').replace(/^\/+|\/+$/g, '');
  if (folder !== '') {
    const refused = whyRefusedKey(folder);
    if (refused !== undefined) throw new SlotRefusal('bad_setting', `the key_prefix setting ${refused}`);
  }
  const requestTimeoutMs = whole(settings, 'request_timeout_ms', DEFAULT_REQUEST_TIMEOUT_MS);
  const callBudgetMs = whole(settings, 'call_budget_ms', DEFAULT_CALL_BUDGET_MS);
  if (requestTimeoutMs > callBudgetMs) {
    throw new SlotRefusal('bad_setting', `the request_timeout_ms setting (${requestTimeoutMs}) is more than the call_budget_ms setting (${callBudgetMs}): one request may not be given longer than the whole call`);
  }
  return {
    bucket,
    region,
    prefix: folder === '' ? '' : `${folder}/`,
    pathStyle: style === 'true',
    accessKeyId,
    secretAccessKey,
    maxFileBytes: whole(settings, 'max_file_bytes', DEFAULT_MAX_FILE_BYTES),
    requestTimeoutMs,
    maxTries: whole(settings, 'max_tries', DEFAULT_MAX_TRIES),
    retryWaitMs: whole(settings, 'retry_wait_ms', DEFAULT_RETRY_WAIT_MS),
    retryGrowth: whole(settings, 'retry_growth', DEFAULT_RETRY_GROWTH),
    retryAfterCapMs: whole(settings, 'retry_after_cap_ms', DEFAULT_RETRY_AFTER_CAP_MS),
    callBudgetMs,
  };
}

/** The install's settings read as a call reads them, with no request: the host hands them to the module at `connect` and `check`.
 *  An install that holds no setting at all is one not connected yet (`add` asks the manifest of it), and there is nothing to read. */
export function checkInstall(settings: Record<string, unknown>): void {
  if (Object.keys(settings).length === 0) return;
  try {
    readInstall(settings);
  } catch (error) {
    throw withoutTheSecrets(error, settings);
  }
}

// ── The key ─────────────────────────────────────────────────────────────────

/** Why a key cannot be sent to the store, or undefined. The host builds and checks every key already; this module is the last hand before the store, so it checks again. */
function whyRefusedKey(key: string): string | undefined {
  if (key === '') return 'is empty';
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f]/.test(key)) return 'holds a NUL or another control character';
  if (key.startsWith('/')) return 'begins with a slash';
  for (const segment of key.split('/')) {
    if (segment === '..') return 'holds a ".." part';
    if (segment === '' || segment === '.') return 'holds an empty or "." part';
  }
  return undefined;
}

function keyOf(params: Record<string, unknown>, install: Install): string {
  const key = params.key;
  if (typeof key !== 'string') throw new SlotRefusal('bad_request', 'key: expected the key the host built');
  const refused = whyRefusedKey(key);
  if (refused !== undefined) throw new SlotRefusal('bad_key', `the key ${JSON.stringify(key)} ${refused}; the module sends the store only the keys the host built`);
  return `${install.prefix}${key}`;
}

// ── The store ───────────────────────────────────────────────────────────────

/** What a request reaches the store through. */
export interface Reaching {
  fetch(url: string, init: { method: string; headers: Record<string, string>; body?: Uint8Array; redirect?: 'manual' }): Promise<{ status: number; headers: { get(name: string): string | null }; arrayBuffer(): Promise<ArrayBuffer> }>;
  /** The host's `base_url_override` for this install: a store that is not AWS (MinIO, R2, a test fake). */
  baseUrl: string | undefined;
  now(): number;
  /** Waits between two tries of a request. */
  sleep(ms: number): Promise<void>;
}

interface Reply {
  status: number;
  contentLength: number | undefined;
  retryAfter: string | null;
  body(): Promise<Uint8Array>;
}

const ADDRESS = /^(https?):\/\/([^/?#]+)((?:\/[^?#]*)?)$/;

function amzDateOf(millis: number): string {
  return new Date(millis).toISOString().replace(/[-:]/g, '').replace(/\.\d{3}/, '');
}

/** The scheme, host and path the requests of this install go to, and the path the bucket sits at. */
function address(install: Install, baseUrl: string | undefined): { scheme: string; host: string; root: string } {
  if (baseUrl !== undefined) {
    const parts = ADDRESS.exec(baseUrl.replace(/\/+$/, ''));
    if (parts === null) throw new SlotRefusal('bad_setting', 'the base_url_override setting is not an http or https address with a host');
    if (parts[2].includes('@')) throw new SlotRefusal('bad_setting', 'the base_url_override setting holds user info (a name or password before an @), which this module does not send');
    return { scheme: parts[1], host: parts[2], root: `${parts[3]}/${encodedPath(install.bucket)}` };
  }
  return install.pathStyle
    ? { scheme: 'https', host: `s3.${install.region}.amazonaws.com`, root: `/${encodedPath(install.bucket)}` }
    : { scheme: 'https', host: `${install.bucket}.s3.${install.region}.amazonaws.com`, root: '' };
}

const DEFAULT_PORT: Record<string, string> = { http: ':80', https: ':443' };

/** A header value every `fetch` sends as it is: tabs and printable ASCII, so no line break. */
const HEADER_VALUE = /^[\t\x20-\x7e]*$/;

/**
 * One signed request, sent once. The request is built whole, its address, headers and signature, before anything is sent, so a
 * throw while building is an ordinary refusal; a request that was then not answered in time, or whose sending
 * failed, throws `NoAnswer`; any answer, a failure too, is handed to `read`. `request_timeout_ms` holds until `read` ends, its
 * reading of the answer's body included.
 */
async function sendOnce<T>(install: Install, reaching: Reaching, request: Request, limit: { ms: number; setting: string }, read: (reply: Reply) => Promise<T>): Promise<T> {
  const { scheme, host, root } = address(install, reaching.baseUrl);
  const path = `${root}/${encodedPath(request.key)}`;
  const payloadHash = toHex(sha256(request.body ?? new Uint8Array(0)));
  const amzDate = amzDateOf(reaching.now());
  const signedHost = host.endsWith(DEFAULT_PORT[scheme]) ? host.slice(0, -DEFAULT_PORT[scheme].length) : host;
  const signed = { host: signedHost, 'x-amz-content-sha256': payloadHash, 'x-amz-date': amzDate };
  // `host` is signed but not set: the component's `fetch` takes it from the address.
  const { host: _signedHost, ...unsent } = signed;
  const headers: Record<string, string> = {
    ...unsent,
    ...(request.contentType !== undefined ? { 'content-type': request.contentType } : {}),
    authorization: authorization({ method: request.method, path, headers: signed, payloadHash, amzDate, region: install.region, accessKeyId: install.accessKeyId, secretAccessKey: install.secretAccessKey }),
  };
  for (const [name, value] of Object.entries(headers)) {
    if (!HEADER_VALUE.test(value)) throw new SlotRefusal('bad_request', `the ${name} header holds a character other than printable ASCII (a line break, say), so the request is not sent`);
  }
  const url = `${scheme}://${host}${path}`;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timedOut = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new NoAnswer(`no answer within the ${limit.setting} setting, ${limit.ms} ms`)), limit.ms);
  });
  // Raced again by every body read; one nobody races still settles without an unhandled rejection.
  timedOut.catch(() => undefined);
  try {
    let answered;
    try {
      answered = await Promise.race([reaching.fetch(url, { method: request.method, headers, body: request.body, redirect: 'manual' }), timedOut]);
    } catch (error) {
      if (error instanceof NoAnswer) throw error;
      // The call is over, so another try is another request the host refuses; the answer is the same as for a store that did not answer.
      if (endedByHost(error)) throw new CallOver(`the host ended the call this request was made for`);
      throw new NoAnswer(`the connection to the store failed (${error instanceof Error ? error.message : String(error)})`);
    }
    const length = Number(answered.headers.get('content-length'));
    const fetched = answered;
    return await read({
      status: fetched.status,
      contentLength: Number.isSafeInteger(length) && fetched.headers.get('content-length') !== null ? length : undefined,
      retryAfter: fetched.headers.get('retry-after'),
      body: async () => new Uint8Array(await Promise.race([fetched.arrayBuffer(), timedOut])),
    });
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

class NoAnswer extends Error {}
/** A try the host ended with its call: answered as no answer is, and never tried again. */
class CallOver extends NoAnswer {}

interface Request {
  method: string;
  key: string;
  body?: Uint8Array;
  contentType?: string;
}

/** A try that is to be made again, after `waitMs`. */
class Again {
  constructor(readonly status: number, readonly waitMs: number) {}
}

/** Whether a try that got this answer is made again; any other status is final. */
const triedAgainAfter = (status: number): boolean => status === 429 || status >= 500;

/** The wait after the `failed`th try: the store's whole seconds of `Retry-After` up to the cap, else a short wait that grows. */
function waitAfter(install: Install, failed: number, retryAfter: string | null): number {
  const seconds = retryAfter !== null && /^\d{1,6}$/.test(retryAfter.trim()) ? Number(retryAfter.trim()) : undefined;
  if (seconds !== undefined) return Math.min(seconds * 1000, install.retryAfterCapMs);
  return install.retryWaitMs * install.retryGrowth ** (failed - 1);
}

/**
 * One request, tried again while the store answers 429 or 500 and over, or does not answer, up to `max_tries` tries in
 * all and within `call_budget_ms` from the first request to the answer. A try is the same request again (the same key, the
 * same body bytes), signed afresh. Trying a put again is sound whether or not an earlier try stored it: the same bytes
 * under the same key are the same object. `read` is told whether an earlier try may have stored the object (it was
 * answered 500 or over, or not answered), since a final answer of any kind then no longer proves the object is not there.
 * A try is cut at what is left of the budget; a wait that would leave none is not made, and the call answers as when the
 * tries are used up, saying the budget was reached.
 */
async function send<T>(install: Install, reaching: Reaching, request: Request, read: (reply: Reply, earlierMayHaveStored: boolean) => Promise<T>): Promise<T> {
  const began = reaching.now();
  const budgetEnds = (waitMs: number) => reaching.now() - began + waitMs >= install.callBudgetMs;
  const budgetNote = (tried: number) => `the call_budget_ms setting, ${install.callBudgetMs} ms, was reached after ${tried} ${tried === 1 ? 'try' : 'tries'}`;
  let earlierMayHaveStored = false;
  for (let tried = 1; ; tried += 1) {
    const left = install.callBudgetMs - (reaching.now() - began);
    const limit = left < install.requestTimeoutMs ? { ms: Math.max(1, left), setting: 'call_budget_ms' } : { ms: install.requestTimeoutMs, setting: 'request_timeout_ms' };
    const last = tried >= install.maxTries;
    let outcome: T | Again;
    try {
      outcome = await sendOnce(install, reaching, request, limit, async (reply) => {
        if (last || !triedAgainAfter(reply.status)) return read(reply, earlierMayHaveStored);
        const waitMs = waitAfter(install, tried, reply.retryAfter);
        if (!budgetEnds(waitMs)) return new Again(reply.status, waitMs);
        try {
          return await read(reply, earlierMayHaveStored);
        } catch (error) {
          throw error instanceof SlotRefusal ? new SlotRefusal(error.code, `${error.message}; ${budgetNote(tried)}`, error.data) : error;
        }
      });
    } catch (error) {
      if (!(error instanceof NoAnswer) || error instanceof CallOver || last) throw error;
      earlierMayHaveStored = true;
      const waitMs = waitAfter(install, tried, null);
      if (budgetEnds(waitMs)) throw new NoAnswer(`${error.message}; ${budgetNote(tried)}`);
      await reaching.sleep(waitMs);
      continue;
    }
    if (!(outcome instanceof Again)) return outcome;
    earlierMayHaveStored ||= outcome.status >= 500;
    await reaching.sleep(outcome.waitMs);
  }
}

/** The text of a store's failure answer: its status, its error code and message. */
async function failureText(reply: Reply): Promise<string> {
  const redirect = reply.status >= 300 && reply.status < 400;
  if (redirect) return `the store answered a redirect (${reply.status}), which this module does not follow: check the bucket, region and base_url_override settings`;
  let body = '';
  try {
    body = new TextDecoder().decode((await reply.body()).slice(0, 4000));
  } catch {
    // The answer's body is only detail.
  }
  const code = /<Code>([^<]{1,100})<\/Code>/.exec(body)?.[1];
  const message = /<Message>([^<]{1,500})<\/Message>/.exec(body)?.[1];
  const hint = reply.status === 401 || reply.status === 403 ? ': check access_key_id, secret_access_key, region and the bucket\'s policy' : '';
  return `the store answered ${reply.status}${code !== undefined ? ` (${code})` : ''}${message !== undefined ? `: ${message}` : ''}${hint}`;
}

async function refused(reply: Reply): Promise<SlotRefusal> {
  return new SlotRefusal('store_failed', await failureText(reply));
}

/** A request that got no answer is refused by `what`; any other throw (a request refused while it was built) is passed on. */
function noAnswerRefusal(error: unknown, what: string): unknown {
  if (!(error instanceof NoAnswer)) return error;
  return new SlotRefusal('store_unreachable', `${what}: ${error.message}`);
}

// ── The four methods ────────────────────────────────────────────────────────

async function put(params: Record<string, unknown>, install: Install, reaching: Reaching): Promise<Record<string, unknown>> {
  const key = keyOf(params, install);
  if (typeof params.bytes !== 'string') throw new SlotRefusal('bad_request', 'files.put: bytes: expected the file, base64');
  const size = Math.floor((params.bytes.length / 4) * 3) - (params.bytes.endsWith('==') ? 2 : params.bytes.endsWith('=') ? 1 : 0);
  if (size > install.maxFileBytes) throw new SlotRefusal('file_too_large', `the file is ${size} bytes; this module stores at most ${install.maxFileBytes} bytes of one file (the max_file_bytes setting)`);
  const body = fromBase64(params.bytes);
  if (body === undefined) throw new SlotRefusal('bad_request', 'files.put: bytes: expected the file, base64');
  const contentType = typeof params.contentType === 'string' && params.contentType !== '' ? params.contentType : 'application/octet-stream';
  try {
    await send(install, reaching, { method: 'PUT', key, body, contentType }, async (reply, earlierMayHaveStored) => {
      if (reply.status >= 200 && reply.status < 300) return;
      // S3 can keep the object and still answer 500 or 503; an earlier try that was answered so or not answered may have kept it too.
      if (reply.status >= 500 || earlierMayHaveStored) throw new SlotRefusal(MAY_HAVE_STORED_CODE, await failureText(reply));
      throw await refused(reply);
    });
  } catch (error) {
    if (!(error instanceof NoAnswer)) throw error;
    // Sent, or on its way: the object may be in the bucket, so the host keeps the file's row for the collector.
    throw new SlotRefusal(MAY_HAVE_STORED_CODE, `the put of ${JSON.stringify(key)} was sent to the store and was not answered (${error.message})`);
  }
  return { key: params.key };
}

async function owns(params: Record<string, unknown>, install: Install, reaching: Reaching): Promise<Record<string, unknown>> {
  const key = keyOf(params, install);
  try {
    return await send(install, reaching, { method: 'HEAD', key }, async (reply) => {
      if (reply.status === 404) return { owns: false };
      if (reply.status >= 200 && reply.status < 300) return { owns: true };
      throw await refused(reply);
    });
  } catch (error) {
    throw noAnswerRefusal(error, 'files.owns could not ask the store');
  }
}

async function open(params: Record<string, unknown>, install: Install, reaching: Reaching): Promise<Record<string, unknown>> {
  const key = keyOf(params, install);
  const tooLarge = (size: number) => new SlotRefusal('file_too_large', `the object is ${size} bytes; this module opens at most ${install.maxFileBytes} bytes of one file (the max_file_bytes setting)`);
  try {
    return await send(install, reaching, { method: 'GET', key }, async (reply) => {
      if (reply.status === 404) throw new SlotRefusal('not_found', `no object ${JSON.stringify(key)} in the bucket`);
      if (reply.status < 200 || reply.status >= 300) throw await refused(reply);
      if (reply.contentLength !== undefined && reply.contentLength > install.maxFileBytes) throw tooLarge(reply.contentLength);
      let bytes: Uint8Array;
      try {
        bytes = await reply.body();
      } catch (error) {
        if (error instanceof NoAnswer) throw error;
        throw new SlotRefusal('store_unreachable', `files.open could not read the store's answer: ${error instanceof Error ? error.message : String(error)}`);
      }
      if (bytes.length > install.maxFileBytes) throw tooLarge(bytes.length);
      return { key: params.key, bytes: toBase64(bytes) };
    });
  } catch (error) {
    throw noAnswerRefusal(error, 'files.open could not ask the store');
  }
}

async function remove(params: Record<string, unknown>, install: Install, reaching: Reaching): Promise<null> {
  const key = keyOf(params, install);
  try {
    return await send(install, reaching, { method: 'DELETE', key }, async (reply) => {
      // S3 answers a delete of an absent object 204 as well; a store that answers 404 means the same.
      if (reply.status === 404) throw new SlotRefusal('not_found', `no object ${JSON.stringify(key)} in the bucket`);
      if (reply.status < 200 || reply.status >= 300) throw await refused(reply);
      return null;
    });
  } catch (error) {
    throw noAnswerRefusal(error, 'files.delete could not ask the store');
  }
}

// ── The secrets, taken out of any text that leaves ──────────────────────────

const MARK = '[a secret setting]';
/** The shortest run of a secret that is taken out wherever it appears. */
const RUN = 6;
const MOST_SHOWN = 2_000;

/** `whole` with every run of 6 or more characters that also appears in one of the `secrets` taken out (each stretch of such runs becomes one mark). */
export function withoutSecrets(whole: string, secrets: string[]): string {
  const words = whole.length > MOST_SHOWN ? `${whole.slice(0, MOST_SHOWN)}… (cut at 2,000 characters)` : whole;
  const runs = new Set<string>();
  for (const secret of secrets) {
    if (secret.length < RUN) continue;
    for (let at = 0; at + RUN <= secret.length; at += 1) runs.add(secret.slice(at, at + RUN));
  }
  if (runs.size === 0) return words;
  const taken = new Array<boolean>(words.length).fill(false);
  for (let at = 0; at + RUN <= words.length; at += 1) if (runs.has(words.slice(at, at + RUN))) taken.fill(true, at, at + RUN);
  let kept = '';
  for (let at = 0; at < words.length; at += 1) {
    if (!taken[at]) kept += words[at];
    else if (at === 0 || !taken[at - 1]) kept += MARK;
  }
  return kept;
}

function secretsOf(settings: Record<string, unknown>): string[] {
  return ['access_key_id', 'secret_access_key'].map((name) => settings[name]).filter((value): value is string => typeof value === 'string' && value !== '');
}

function withoutTheSecrets(error: unknown, settings: Record<string, unknown>): unknown {
  if (!(error instanceof Error)) return error;
  const secrets = secretsOf(settings);
  if (error instanceof SlotRefusal) return new SlotRefusal(error.code, withoutSecrets(error.message, secrets), error.data);
  return new Error(withoutSecrets(error.message, secrets));
}

/** The role's answers, reaching the store through `reaching`, made for each call from its `ctx`. */
export function filesAnswer(reaching: (ctx: SlotContext) => Reaching): SlotAnswer {
  const answer: SlotAnswer = async (method, params, settings, ctx) => {
    const install = readInstall(settings);
    switch (method) {
      case 'files.put':
        return put(params, install, reaching(ctx));
      case 'files.owns':
        return owns(params, install, reaching(ctx));
      case 'files.open':
        return open(params, install, reaching(ctx));
      case 'files.delete':
        return remove(params, install, reaching(ctx));
      default:
        throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    }
  };
  return async (method, params, settings, ctx) => {
    try {
      return await answer(method, params, settings, ctx);
    } catch (error) {
      throw withoutTheSecrets(error, settings);
    }
  };
}
