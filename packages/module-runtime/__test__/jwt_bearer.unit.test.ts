// A `jwtBearer` credential on a Node host: the declaration read under listen-fire's rules (the cases shared with
// its Rust host in crates/lf/testdata/jwt_bearer/declarations.json), the pin, the signed statement and the
// exchange, against keys made for tests and a fake token address that is a function, not a network.

import { createPublicKey, generateKeyPairSync, verify } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { WireCredentialDeclaration } from 'engine-contracts';

import { contentVersion, createSecretsFamily, SecretRefreshFailed, type SecretsBackend } from '../secrets/family';
import {
  DEFAULT_TOKEN_SETTINGS,
  approvedModuleName,
  fromKeyFile,
  heldDeclaration,
  jwtBearerRefresher,
  pinFields,
  refuseDeclarations,
  refuseKeyInSettings,
  refuseTokenFieldsGiven,
  refuseTokenUpdate,
  sentFields,
  signingKey,
  tokenPinOf,
  tokenSettingsOf,
  withTokenAddressOverride,
  type JwtBearerCredential,
  type Reaching,
  type TokenSettings,
} from '../secrets/jwt_bearer';
import { createMemoryVault } from '../secrets/memory';

const TESTDATA = join(__dirname, '../../../crates/lf/testdata/jwt_bearer');
const read = (name: string) => readFileSync(join(TESTDATA, name), 'utf8');

interface Accepted {
  about: string;
  module: string;
  override?: string;
  declaration: unknown;
  sameAs?: number;
  digest: string;
  keyField: string;
  keptFields: string;
}
interface Refusal {
  about: string;
  change?: Record<string, unknown>;
  fields?: unknown;
  reaching?: { component?: { hosts: string[]; anyHost: boolean }; url?: { thisMachine: boolean } };
  methods?: string[];
  why?: string;
  shape?: boolean;
  /** Declaration text a Rust host cannot parse and a JavaScript host reads. */
  unreadable?: boolean;
  json?: string;
  inputs?: { settings?: string[]; positionArgs?: string[]; authField?: string };
}
const shared: { accepted: Accepted[]; refused: Refusal[]; refusedBase: Record<string, unknown> } = JSON.parse(read('declarations.json'));

function jwtBearerOf(raw: unknown): JwtBearerCredential {
  const parsed = WireCredentialDeclaration.parse(raw);
  if (parsed.kind !== 'jwtBearer') throw new Error('not a jwtBearer declaration');
  return parsed;
}

function refusedDeclaration(refusal: Refusal): unknown {
  const base = structuredClone(shared.refusedBase);
  const block: Record<string, unknown> = { ...(base.jwtBearer as Record<string, unknown>) };
  const claims: Record<string, unknown> = { ...(block.claims as Record<string, unknown>) };
  for (const [member, value] of Object.entries(refusal.change ?? {})) {
    // Defined as a member, as JSON.parse does: assigning `__proto__` would set the prototype instead.
    if (member.startsWith('claims.')) Object.defineProperty(claims, member.slice('claims.'.length), { value, enumerable: true, writable: true, configurable: true });
    else block[member] = value;
  }
  return { ...base, ...(refusal.fields !== undefined ? { fields: refusal.fields } : {}), jwtBearer: { ...block, claims } };
}

function reachingOf(refusal: Refusal): Reaching {
  if (refusal.reaching?.component !== undefined) return { kind: 'component', hosts: refusal.reaching.component };
  if (refusal.reaching?.url !== undefined) return { kind: 'url', thisMachine: refusal.reaching.url.thisMachine };
  return { kind: 'inProcess' };
}

describe('the declarations listen-fire reads on both hosts', () => {
  test.each(shared.accepted.map((c, at) => [c.about, at] as const))('%s: the same pin as listen-fire', (_about, at) => {
    const accepted = shared.accepted[at]!;
    const declaration = jwtBearerOf(accepted.declaration);
    expect(() => refuseDeclarations({ module: 'm', package: accepted.module, reaching: { kind: 'inProcess' }, methods: [] }, [declaration])).not.toThrow();
    const held = accepted.override === undefined ? declaration : withTokenAddressOverride('m', declaration, accepted.override, { allowOverride: true });
    const pin = tokenPinOf(held, accepted.module);
    expect(pin).toEqual({ digest: accepted.digest, keyField: accepted.keyField, keptFields: accepted.keptFields });
    if (accepted.sameAs !== undefined) expect(pin.digest).toBe(shared.accepted[accepted.sameAs]!.digest);
  });

  test.each(shared.refused.map((c, at) => [c.about, at] as const))('%s: refused as listen-fire refuses it', (_about, at) => {
    const refusal = shared.refused[at]!;
    const parsed = WireCredentialDeclaration.safeParse(refusal.json !== undefined ? JSON.parse(refusal.json) : refusedDeclaration(refusal));
    if (refusal.shape === true) {
      expect(parsed.success).toBe(false);
      return;
    }
    if (!parsed.success) throw new Error(`refused by its shape: ${parsed.error.message}`);
    expect(() => refuseDeclarations({ module: 'm', package: '@acme/wake', reaching: reachingOf(refusal), methods: refusal.methods ?? [], ...refusal.inputs }, [parsed.data])).toThrow(
      new Error(`CREDENTIAL_DECLARATION_REFUSED: module "m": ${refusal.why}`),
    );
  });
});

// ── The token ───────────────────────────────────────────────────────────────

const GOOGLE = jwtBearerOf(shared.refusedBase);
const MODULE = '@acme/wake';
const NOW = 1_800_000_000_000;
const KEY = read('pkcs8_2048.pem');
const PUBLIC = createPublicKey(read('pkcs8_2048.pub.pem'));

function pinned(fields: Record<string, string>, declaration: JwtBearerCredential = GOOGLE): Record<string, string> {
  return { ...fields, ...pinFields(tokenPinOf(declaration, MODULE)) };
}
const ENTRY = () => pinned({ client_email: 'robot@example.test', private_key: KEY });

interface Seen {
  url: string;
  headers: Record<string, string>;
  body: string;
}
function fakeTokenAddress(answer: (seen: Seen) => { status: number; body: unknown }): { fetch: typeof fetch; seen: Seen[] } {
  const seen: Seen[] = [];
  const fake: typeof fetch = async (url, init) => {
    const request = { url: String(url), headers: Object.fromEntries(Object.entries(init?.headers ?? {})), body: String(init?.body ?? '') };
    seen.push(request);
    const { status, body } = answer(request);
    return new Response(typeof body === 'string' ? body : JSON.stringify(body), { status });
  };
  return { fetch: fake, seen };
}
const OK = () => ({ status: 200, body: { access_token: 'ya29.minted', expires_in: 3599 } });

function statementOf(seen: Seen): { claims: Record<string, unknown>; verifies: boolean; signed: string } {
  const signed = new URLSearchParams(seen.body).get('assertion') ?? '';
  const [header, claims, signature] = signed.split('.');
  return {
    claims: JSON.parse(Buffer.from(claims!, 'base64url').toString()),
    verifies: verify('sha256', Buffer.from(`${header}.${claims}`), PUBLIC, Buffer.from(signature!, 'base64url')),
    signed,
  };
}

function familyOver(fields: Record<string, string>) {
  const vault = createMemoryVault({ gsa: fields });
  return { vault, family: createSecretsFamily({ backend: vault }) };
}

async function refresh(input: { fields: Record<string, string>; answer?: (seen: Seen) => { status: number; body: unknown }; settings?: TokenSettings; now?: number; declaration?: JwtBearerCredential }) {
  const { vault, family } = familyOver(input.fields);
  const tokens = fakeTokenAddress(input.answer ?? OK);
  const refresher = jwtBearerRefresher({ module: MODULE, declaration: input.declaration ?? GOOGLE, fetch: tokens.fetch, now: () => input.now ?? NOW, settings: input.settings ?? { ...DEFAULT_TOKEN_SETTINGS, allowTokenAddressOverride: true } });
  const outcome = await family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher }).then(
    (record) => ({ ok: true as const, record }),
    (error: unknown) => ({ ok: false as const, error }),
  );
  return { outcome, seen: tokens.seen, stored: async () => (await vault.resolve('gsa'))?.fields ?? {}, family, refresher };
}

function messageOf(outcome: { ok: true } | { ok: false; error: unknown }): string {
  if (outcome.ok) throw new Error('it did not fail');
  return outcome.error instanceof Error ? outcome.error.message : String(outcome.error);
}

const KEY_LINES = KEY.split('\n').filter((line) => line.length > 40);
function expectNoKey(text: string): void {
  expect(text).not.toContain('PRIVATE KEY');
  for (const line of KEY_LINES) expect(text).not.toContain(line);
}

describe('the token a Node host makes', () => {
  test('a statement verifies with the public half; exp - iat is the declared lifetime; aud is the address posted to', async () => {
    const { outcome, seen, stored } = await refresh({ fields: ENTRY() });
    expect(outcome.ok).toBe(true);
    expect(seen).toHaveLength(1);
    const { claims, verifies } = statementOf(seen[0]!);
    expect(verifies).toBe(true);
    expect(claims).toEqual({ iss: 'robot@example.test', aud: 'https://oauth2.googleapis.com/token', iat: NOW / 1000 - 60, exp: NOW / 1000 - 60 + 300 });
    expect(seen[0]!.headers['user-agent']).toBe('listen-fire');
    const fields = await stored();
    expect(fields.access_token).toBe('ya29.minted');
    expect(fields.expires_at).toBe(new Date(NOW + 3599_000).toISOString());
    expect(fields.lf_token_attempted_at).toBe(new Date(NOW).toISOString());
  });

  test('a PKCS #1 key signs as a PKCS #8 key does', async () => {
    const pkcs1 = read('pkcs1_2048.pem');
    const { outcome, seen } = await refresh({ fields: pinned({ client_email: 'robot@example.test', private_key: pkcs1.replaceAll('\n', '\\n') }) });
    expect(outcome.ok).toBe(true);
    const [header, claims, signature] = statementOf(seen[0]!).signed.split('.');
    expect(verify('sha256', Buffer.from(`${header}.${claims}`), createPublicKey(read('pkcs1_2048.pub.pem')), Buffer.from(signature!, 'base64url'))).toBe(true);
  });

  test('a key over 4096 bits, or one that is not a key, is SIGNING_KEY_INVALID, and no part of it is said', async () => {
    const text = 'SIGNING_KEY_INVALID: credential "gsa": the field private_key is not a private key listen-fire can sign with (PKCS #8 or PKCS #1 RSA, 2048 to 4096 bits)';
    for (const value of [read('pkcs8_4608.pem'), 'not a key', generateKeyPairSync('ec', { namedCurve: 'P-256' }).privateKey.export({ type: 'pkcs8', format: 'pem' }).toString()]) {
      expect(() => signingKey('gsa', 'private_key', value)).toThrow(new Error(text));
      const { outcome, seen } = await refresh({ fields: pinned({ client_email: 'robot@example.test', private_key: value }) });
      expect(messageOf(outcome)).toContain(text);
      expect(seen).toHaveLength(0);
    }
  });

  test('a credential with no pin is refused, and nothing is signed or sent', async () => {
    const { outcome, seen, stored } = await refresh({ fields: { client_email: 'robot@example.test', private_key: KEY } });
    expect(messageOf(outcome)).toBe(
      'refreshing credential "gsa" failed: TOKEN_DECLARATION_CHANGED: credential "gsa" has no pinned token declaration; store the digest tokenDeclarationOf(@acme/wake) answers in its lf_token_declaration field',
    );
    expect(seen).toHaveLength(0);
    expect((await stored()).lf_token_attempted_at).toBeUndefined();
  });

  test('the pin is compared on the declaration signed from: a changed audience, or the override moved, is refused', async () => {
    const changed = jwtBearerOf({ ...shared.refusedBase, jwtBearer: { ...GOOGLE.jwtBearer, audience: 'tokenOrigin' } });
    const one = await refresh({ fields: ENTRY(), declaration: changed });
    expect(messageOf(one.outcome)).toContain(`TOKEN_DECLARATION_CHANGED: @acme/wake's credential "gsa" declares a token address or claims that were not approved`);
    expect(one.seen).toHaveLength(0);
    // Pinned with the override at one address; the entry's override now names another.
    const atNine = pinned({ client_email: 'robot@example.test', private_key: KEY, oauth_token_url: 'http://127.0.0.1:10/token' }, withTokenAddressOverride(MODULE, GOOGLE, 'http://127.0.0.1:9/token', { allowOverride: true }));
    const two = await refresh({ fields: atNine });
    expect(messageOf(two.outcome)).toContain('TOKEN_DECLARATION_CHANGED');
    expect(two.seen).toHaveLength(0);
    const right = pinned({ client_email: 'robot@example.test', private_key: KEY, oauth_token_url: 'http://127.0.0.1:9/token' }, withTokenAddressOverride(MODULE, GOOGLE, 'http://127.0.0.1:9/token', { allowOverride: true }));
    const three = await refresh({ fields: right });
    expect(three.outcome.ok).toBe(true);
    expect(three.seen[0]!.url).toBe('http://127.0.0.1:9/token');
    expect(statementOf(three.seen[0]!).claims.aud).toBe('http://127.0.0.1:9/token');
  });

  test('a failed exchange leaves a still valid token; a second attempt inside the gap returns the last failure and sends nothing', async () => {
    const holding = { ...ENTRY(), access_token: 'ya29.held', expires_at: new Date(NOW + 20_000).toISOString() };
    const { vault, family } = familyOver(holding);
    let now = NOW;
    const tokens = fakeTokenAddress(() => ({ status: 400, body: { error: 'invalid_grant', error_description: 'Invalid JWT Signature.' } }));
    const refresher = jwtBearerRefresher({ module: MODULE, declaration: GOOGLE, fetch: tokens.fetch, now: () => now });
    const first = await family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher }).catch((error: unknown) => error);
    expect(first).toBeInstanceOf(SecretRefreshFailed);
    expect(String(first)).toContain('HTTP 400 from https://oauth2.googleapis.com: {"error":"invalid_grant","error_description":"Invalid JWT Signature."}');
    const stored = (await vault.resolve('gsa'))!.fields;
    expect(stored.access_token).toBe('ya29.held');
    expect(stored.lf_token_attempted_at).toBe(new Date(NOW).toISOString());
    expect(stored.lf_token_last_failure).toContain('Invalid JWT Signature.');
    now = NOW + 5_000;
    const second = await family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher }).catch((error: unknown) => error);
    expect(String(second)).toContain('(the last attempt, 5000 ms ago; listen-fire makes no other within 10000 ms, LF_TOKEN_ATTEMPT_GAP_MS)');
    expect(tokens.seen).toHaveLength(1);
    now = NOW + 10_000;
    await family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher }).catch(() => undefined);
    expect(tokens.seen).toHaveLength(2);
  });

  test('inside the gap after a good attempt nothing is sent and the token held is the answer', async () => {
    const fields = { ...ENTRY(), access_token: 'ya29.held', expires_at: new Date(NOW + 20_000).toISOString(), lf_token_attempted_at: new Date(NOW - 1_000).toISOString(), lf_token_last_failure: '' };
    const { outcome, seen } = await refresh({ fields });
    expect(outcome.ok && outcome.record.fields.access_token).toBe('ya29.held');
    expect(seen).toHaveLength(0);
  });

  test('one exchange is in flight per credential, however many calls ask at once', async () => {
    // A store with no lock and no version check, so that only the family's own single flight can hold the calls back.
    const stored = ENTRY();
    const unlocked: SecretsBackend = {
      resolve: async () => ({ fields: { ...stored }, version: contentVersion(stored) }),
      writeBack: async (_ref, fields) => {
        Object.assign(stored, fields);
        return { kind: 'written', record: { fields: { ...stored }, version: contentVersion(stored) } };
      },
    };
    const family = createSecretsFamily({ backend: unlocked });
    const requests: string[] = [];
    let open!: () => void;
    const gate = new Promise<void>((done) => {
      open = done;
    });
    const waiting: typeof fetch = async (url) => {
      requests.push(String(url));
      await gate;
      return new Response(JSON.stringify({ access_token: 'ya29.minted', expires_in: 3599 }), { status: 200 });
    };
    const refresher = jwtBearerRefresher({ module: MODULE, declaration: GOOGLE, fetch: waiting, now: () => NOW });
    const seenVersion = (await family.resolve('gsa')).version;
    const calls = [1, 2, 3].map(() => family.refresh('gsa', { seenVersion, refresher }));
    await new Promise((done) => setTimeout(done, 20));
    expect(requests).toHaveLength(1);
    open();
    const records = await Promise.all(calls);
    expect(requests).toHaveLength(1);
    expect(new Set(records.map((record) => record.fields.access_token))).toEqual(new Set(['ya29.minted']));
  });

  test('a lifetime under the shortest is a failed refresh; a huge expires_in or expires_at is capped', async () => {
    const short = await refresh({ fields: ENTRY(), answer: () => ({ status: 200, body: { access_token: 't', expires_in: 119 } }) });
    expect(messageOf(short.outcome)).toContain('the token from https://oauth2.googleapis.com lives 119 seconds, under the shortest listen-fire keeps (120)');
    const huge = await refresh({ fields: ENTRY(), answer: () => ({ status: 200, body: { access_token: 't', expires_in: '1e12' } }) });
    expect(huge.outcome.ok && huge.outcome.record.fields.expires_at).toBe(new Date(NOW + 3600_000).toISOString());
    const at = jwtBearerOf({ ...shared.refusedBase, jwtBearer: { ...GOOGLE.jwtBearer, answer: { token: 'access_token', expiresAt: 'expires_at' } } });
    const late = await refresh({ fields: pinned({ client_email: 'robot@example.test', private_key: KEY }, at), declaration: at, answer: () => ({ status: 200, body: { access_token: 't', expires_at: '2999-01-01T00:00:00Z' } }) });
    expect(late.outcome.ok && late.outcome.record.fields.expires_at).toBe(new Date(NOW + 3600_000).toISOString());
    const negative = await refresh({ fields: ENTRY(), answer: () => ({ status: 200, body: { access_token: 't', expires_in: -5 } }) });
    expect(messageOf(negative.outcome)).toContain('lives a negative time');
  });

  test('an echoed assertion is redacted and control characters stripped; the key is in no failure', async () => {
    const { outcome, stored } = await refresh({ fields: ENTRY(), answer: (seen) => ({ status: 401, body: `bad\u001b[2K assertion ${new URLSearchParams(seen.body).get('assertion')} key ${KEY}` }) });
    const said = messageOf(outcome);
    expect(said).toContain('HTTP 401 from https://oauth2.googleapis.com: bad[2K assertion [redacted]');
    expect(said).not.toContain('\u001b');
    expectNoKey(said);
    expectNoKey((await stored()).lf_token_last_failure ?? '');
  });

  test('a field value that moves the origin, or is dot dot, is TOKEN_ADDRESS_REFUSED', async () => {
    const github = jwtBearerOf({
      name: 'gh', kind: 'jwtBearer', fields: [{ name: 'app_id', secret: false }, { name: 'installation_id', secret: false }, { name: 'private_key' }],
      jwtBearer: { key: 'private_key', algorithm: 'RS256', claims: { iss: { field: 'app_id' } }, audience: 'none', statementSeconds: 540,
        tokenAddress: [{ text: 'https://api.github.com/' }, { text: 'app/installations/' }, { field: 'installation_id' }, { text: '/access_tokens' }], statementIn: 'bearerHeader', answer: { token: 'token', expiresAt: 'expires_at' } },
    });
    for (const value of ['..', '@evil.example', '']) {
      const fields = pinned({ app_id: '1', installation_id: value, private_key: KEY }, github);
      const { outcome, seen } = await refresh({ fields, declaration: github });
      expect(messageOf(outcome)).toContain('TOKEN_ADDRESS_REFUSED: credential "gh": the field installation_id goes into the token address');
      expect(seen).toHaveLength(0);
    }
  });

  test('a hung token address times out in total', async () => {
    const { family } = familyOver(ENTRY());
    const hung: typeof fetch = (_url, init) => new Promise((_done, fail) => init?.signal?.addEventListener('abort', () => fail(init.signal?.reason)));
    const refresher = jwtBearerRefresher({ module: MODULE, declaration: GOOGLE, fetch: hung, now: () => NOW, settings: { ...DEFAULT_TOKEN_SETTINGS, callTimeoutMs: 50 } });
    const failed = await family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher }).catch((error: unknown) => String(error));
    expect(failed).toContain('the token call to https://oauth2.googleapis.com took more than 50 ms (LF_TOKEN_CALL_TIMEOUT_MS)');
  });
});

describe('what a module is sent, and what it may change', () => {
  const ALL = { client_email: 'robot@example.test', private_key: KEY, access_token: 'ya29', expires_at: 'x', lf_token_declaration: 'd', lf_token_attempted_at: 'a', lf_token_last_failure: 'f', lf_token_key_field: 'private_key', lf_token_kept_fields: '[]' };

  test('the key field is never sent, by the declaration or by its stored name, nor any lf_token_ field', () => {
    expect(sentFields('signer', [GOOGLE], ALL)).toEqual({ client_email: 'robot@example.test', access_token: 'ya29', expires_at: 'x' });
    // No declaration to read: the stored name alone withholds it.
    expect(sentFields('signer', [], ALL)).toEqual({ client_email: 'robot@example.test', access_token: 'ya29', expires_at: 'x' });
  });

  test('a private key in another field is refused, naming the field and never the value', () => {
    const text = 'PRIVATE_KEY_IN_FIELD: the field client_email holds a private key; signer is sent every field but private_key';
    expect(() => sentFields('signer', [GOOGLE], { ...ALL, client_email: KEY })).toThrow(new Error(text));
    const keyFile = JSON.stringify({ type: 'service_account', private_key: KEY, client_email: 'r@example.test' });
    expect(() => sentFields('plain', [], { note: keyFile })).toThrow(new Error('PRIVATE_KEY_IN_FIELD: the field note holds a private key; plain is sent every field'));
  });

  test('a module that declares a jwtBearer credential is sent no setting shaped like a private key', () => {
    expect(() => refuseKeyInSettings('signer', [GOOGLE], { note: KEY })).toThrow(new Error('PRIVATE_KEY_IN_FIELD: the field note holds a private key; signer is sent every field but private_key'));
    expect(() => refuseKeyInSettings('signer', [GOOGLE], { note: 'plain' })).not.toThrow();
    // A module that declares none keeps the settings it was given.
    expect(() => refuseKeyInSettings('plain', [], { note: KEY })).not.toThrow();
  });

  test('a module cannot update a claim or address field, the key, a token field or a host field', () => {
    for (const field of ['client_email', 'Private_Key', 'access_token', 'oauth_token_url', 'lf_token_declaration']) {
      expect(() => refuseTokenUpdate('signer', GOOGLE, { [field]: 'x' })).toThrow(
        new Error(`CREDENTIAL_UPDATE_REFUSED: module "signer" answered an update to its credential's ${field}: listen-fire signs with them, and only the person who connected the credential sets them`),
      );
    }
    expect(() => refuseTokenUpdate('signer', GOOGLE, { note: 'x' })).not.toThrow();
  });

  test("a Google JSON key file keeps only the key and the email", () => {
    const file = JSON.stringify({ type: 'service_account', project_id: 'p', private_key_id: 'k', private_key: KEY, client_email: 'robot@example.test', client_id: '1' });
    expect(fromKeyFile(GOOGLE, file)).toEqual({ private_key: KEY, client_email: 'robot@example.test' });
    expect(fromKeyFile(GOOGLE, KEY)).toBeUndefined();
  });
});

describe('the token settings', () => {
  test('each is read by its LF_TOKEN_ name, and a value that cannot be read refuses the start by name', () => {
    const given: Record<string, string> = { LF_TOKEN_CALL_TIMEOUT_MS: '5000', LF_TOKEN_MOST_SECONDS: '1800', LF_TOKEN_ATTEMPT_GAP_MS: '20000', LF_TOKEN_MOST_KEPT_FIELDS: '2' };
    expect(tokenSettingsOf((name) => given[name])).toEqual({ ...DEFAULT_TOKEN_SETTINGS, callTimeoutMs: 5000, mostSeconds: 1800, attemptGapMs: 20000, mostKeptFields: 2 });
    expect(() => tokenSettingsOf((name) => (name === 'LF_TOKEN_MOST_BYTES' ? 'lots' : undefined))).toThrow('LF_TOKEN_MOST_BYTES="lots" is not a positive whole number');
    // Any positive value, as listen-fire's own tool takes: a vault with no lease has nothing to outlast, and the secrets module client's lease follows it (`SecretsSlotBackend.leaseFor`).
    expect(tokenSettingsOf((name) => (name === 'LF_TOKEN_CALL_TIMEOUT_MS' ? '25000' : undefined)).callTimeoutMs).toBe(25000);
    expect(tokenSettingsOf((name) => (name === 'LF_TOKEN_CALL_TIMEOUT_MS' ? '600000' : undefined)).callTimeoutMs).toBe(600000);
  });
});

describe('an oauth_token_url the credential holds', () => {
  test('an empty one is no override, and one of white space only is refused: off by name, on because it is no origin', () => {
    expect(heldDeclaration(MODULE, GOOGLE, { oauth_token_url: '' })).toBe(GOOGLE);
    expect(() => heldDeclaration(MODULE, GOOGLE, { oauth_token_url: '   ' })).toThrow('is not accepted on this host');
    expect(() => heldDeclaration(MODULE, GOOGLE, { oauth_token_url: '   ' }, { allowOverride: true })).toThrow('must start with the whole origin');
  });
});

describe('the rules a Node host holds as listen-fire does', () => {
  const at = jwtBearerOf({ ...shared.refusedBase, jwtBearer: { ...GOOGLE.jwtBearer, answer: { token: 'access_token', expiresAt: 'expires_at' } } });
  const answeringAt = (expiresAt: string) => refresh({ fields: pinned({ client_email: 'robot@example.test', private_key: KEY }, at), declaration: at, answer: () => ({ status: 200, body: { access_token: 't', expires_at: expiresAt } }) });

  test('an expires_at with no zone is not read as the host\'s local time; a Z, an offset and a date are', async () => {
    const none = await answeringAt('2999-01-01T10:00:00');
    expect(messageOf(none.outcome)).toContain('gives no lifetime listen-fire can read in expires_at');
    for (const text of ['2999-01-01T10:00:00Z', '2999-01-01T10:00:00.5+02:00', '2999-01-01']) {
      expect((await answeringAt(text)).outcome.ok).toBe(true);
    }
  });

  test('a token, its end or an lf_token_ field other than the pin is not given at connect', () => {
    const given = (fields: Record<string, string>) => () => refuseTokenFieldsGiven({ connection: 'gsa', module: 'signer', declarations: [GOOGLE], given: fields });
    for (const field of ['access_token', 'Expires_At', 'lf_token_attempted_at', 'lf_token_last_failure', 'lf_token_other']) {
      expect(given({ client_email: 'a', private_key: KEY, [field]: 'x' })).toThrow(
        new Error(`the credential for connection "gsa" names ${field}, which this host writes itself on the jwtBearer credential of signer`),
      );
    }
    expect(given({ client_email: 'a', private_key: KEY, lf_token_declaration: 'd', lf_token_key_field: 'k', lf_token_kept_fields: '[]' })).not.toThrow();
    expect(() => refuseTokenFieldsGiven({ connection: 'c', module: 'plain', declarations: [], given: { access_token: 'x' } })).not.toThrow();
  });

  test('a store that fails to keep a good token says its failure without the token', async () => {
    const stored = ENTRY();
    const failing: SecretsBackend = {
      resolve: async () => ({ fields: { ...stored }, version: contentVersion(stored) }),
      writeBack: async (_ref, fields) => {
        throw new Error(`disk refused ${JSON.stringify(fields)}`);
      },
    };
    const family = createSecretsFamily({ backend: failing });
    const refresher = jwtBearerRefresher({ module: MODULE, declaration: GOOGLE, fetch: fakeTokenAddress(OK).fetch, now: () => NOW });
    const failed = await family.refresh('gsa', { seenVersion: (await family.resolve('gsa')).version, refresher }).catch((error: unknown) => String(error));
    expect(failed).toContain('disk refused');
    expect(failed).not.toContain('ya29.minted');
  });

  test('a package is approved without its version range', () => {
    expect([approvedModuleName('@acme/wake@^1'), approvedModuleName('@acme/wake@1.2.3'), approvedModuleName('@acme/wake'), approvedModuleName('wake')]).toEqual(['@acme/wake', '@acme/wake', '@acme/wake', 'wake']);
  });
});

// A fixture's own check: the key lines `expectNoKey` looks for are really in the key.
test('the key check finds the key', () => {
  expect(KEY_LINES.length).toBeGreaterThan(5);
  expect(() => expectNoKey(`x ${KEY_LINES[3]} y`)).toThrow();
});
