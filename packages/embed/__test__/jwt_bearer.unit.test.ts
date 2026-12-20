// A module loaded in process that declares a `jwtBearer` credential: the embedder makes its token from the key,
// against a fake token address on loopback that verifies each statement with the public half of a key made for
// tests, and hands the module the token, never the key.

import { createPublicKey, verify } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { join } from 'node:path';

import type { Adapter } from 'movement-engine/public/adapter';
import { BASE_RUNTIME_CAPABILITIES, type WireCredentialDeclarationShape } from 'engine-contracts';
import { createMemoryVault } from 'movement-engine/public/secrets';
import { defineModule, googleServiceAccountCredential, type CredentialFields, type ModuleContext } from 'module-kit';

import { createEmbeddedHost } from '..';

const TESTDATA = join(__dirname, '../../../crates/lf/testdata/jwt_bearer');
const read = (name: string) => readFileSync(join(TESTDATA, name), 'utf8');
const KEY = read('pkcs8_2048.pem');
const PUBLIC = createPublicKey(read('pkcs8_2048.pub.pem'));
const shared = JSON.parse(read('declarations.json'));
/** The shared case listen-fire's Rust host pins too: Google, with the operator's override to loopback. */
const PINNED_BY_RUST: { module: string; override: string; declaration: WireCredentialDeclarationShape; digest: string } = shared.accepted[2];
const GOOGLE: WireCredentialDeclarationShape = PINNED_BY_RUST.declaration;

interface Statement {
  claims: Record<string, unknown>;
  verifies: boolean;
}

/** A token address on loopback: it verifies each statement and answers a new token for each. */
async function fakeTokenAddress(): Promise<{ url: string; statements: Statement[]; close: () => Promise<void> }> {
  const statements: Statement[] = [];
  const server: Server = createServer((request, response) => {
    let body = '';
    request.on('data', (chunk: Buffer) => (body += chunk.toString()));
    request.on('end', () => {
      const [header, claims, signature] = (new URLSearchParams(body).get('assertion') ?? '..').split('.');
      statements.push({
        claims: JSON.parse(Buffer.from(claims ?? '', 'base64url').toString() || '{}'),
        verifies: verify('sha256', Buffer.from(`${header}.${claims}`), PUBLIC, Buffer.from(signature ?? '', 'base64url')),
      });
      response.writeHead(200, { 'content-type': 'application/json' });
      response.end(JSON.stringify({ access_token: `ya29.minted-${statements.length}`, expires_in: 3599 }));
    });
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const { port } = server.address() as AddressInfo;
  return { url: `http://127.0.0.1:${port}/token`, statements, close: () => new Promise((closed) => server.close(() => closed())) };
}

/** A module that records the credential fields it is handed, and answers an update it is told to make. */
function signerModule(seen: CredentialFields[], options: { declaration?: WireCredentialDeclarationShape; update?: CredentialFields; positionArgs?: { name: string; optionsFrom: string }[] } = {}) {
  const declaration = options.declaration ?? GOOGLE;
  return defineModule({
    kind: 'adapter',
    name: '@test/signer',
    manifest: {
      adapterType: 'signer',
      displayName: 'Signer',
      description: 'A module whose credential is a key.',
      supportedTriggers: [],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated'],
      declaredCredentials: [declaration.name],
      ...(options.positionArgs !== undefined ? { positionArgs: options.positionArgs } : {}),
    },
    credentials: [declaration],
    create: (ctx: ModuleContext) => {
      const adapter: Adapter = {
        adapterType: 'signer',
        supportedTriggers: [],
        runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
        listEntryPoints: async () => {
          seen.push(await ctx.credential.fields());
          if (options.update !== undefined) await ctx.credential.update(options.update);
          return [];
        },
        describe: async () => null,
        resolveEntity: async () => ({ candidates: [] }),
        getFieldValue: async () => null,
        getRelated: async () => [],
        createRecord: async () => {
          throw new Error('not used');
        },
        updateRecord: async () => {
          throw new Error('not used');
        },
        deleteRecord: async () => {
          throw new Error('not used');
        },
      };
      return adapter;
    },
  });
}

let tokens: Awaited<ReturnType<typeof fakeTokenAddress>>;
beforeEach(async () => {
  tokens = await fakeTokenAddress();
});
afterEach(() => tokens.close());

const KEY_LINES = KEY.split('\n').filter((line) => line.length > 40);
function expectNoKey(text: string): void {
  expect(text).not.toContain('PRIVATE KEY');
  for (const line of KEY_LINES) expect(text).not.toContain(line);
}

/** The credential a program connects with: the key, the email, the override to the fake, and the pin. */
function pinnedCredential(host: ReturnType<typeof createEmbeddedHost>, module: ReturnType<typeof signerModule>, extra: Record<string, string> = {}) {
  const [declared] = host.tokenDeclarationOf(module, { oauthTokenUrl: tokens.url });
  return { client_email: 'robot@example.test', private_key: KEY, oauth_token_url: tokens.url, ...declared!.fields, ...extra };
}

test('an embedded adapter is handed the token the host made from the key, never the key or a host field', async () => {
  const seen: CredentialFields[] = [];
  const signer = signerModule(seen);
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  await host.connect('acme', { name: 'gsa', module: signer, credential: pinnedCredential(host, signer) });
  await host.catalog('acme');
  expect(tokens.statements).toHaveLength(1);
  const [statement] = tokens.statements;
  expect(statement!.verifies).toBe(true);
  expect(statement!.claims.iss).toBe('robot@example.test');
  expect(statement!.claims.aud).toBe(tokens.url);
  expect(Number(statement!.claims.exp) - Number(statement!.claims.iat)).toBe(300);
  expect(seen).toHaveLength(1);
  expect(seen[0]!.access_token).toBe('ya29.minted-1');
  expect(Object.keys(seen[0]!).filter((name) => name === 'private_key' || name.startsWith('lf_token_'))).toEqual([]);
  expectNoKey(JSON.stringify(seen));
});

test("a module that declares the kit's Google credential puts the host's token on its own request and is never sent the key", async () => {
  const requests: { authorization: string | undefined; body: string }[] = [];
  const vendor: Server = createServer((request, response) => {
    let body = '';
    request.on('data', (chunk: Buffer) => (body += chunk.toString()));
    request.on('end', () => {
      requests.push({ authorization: request.headers.authorization, body });
      response.writeHead(200, { 'content-type': 'application/json' });
      response.end('[]');
    });
  });
  await new Promise<void>((listening) => vendor.listen(0, '127.0.0.1', listening));
  const vendorUrl = `http://127.0.0.1:${(vendor.address() as AddressInfo).port}/v1/things`;
  const scope = 'https://www.googleapis.com/auth/cloud-tasks';
  const seen: CredentialFields[] = [];
  const declaration = googleServiceAccountCredential(scope);
  const caller = defineModule({
    kind: 'adapter',
    name: '@test/caller',
    manifest: {
      adapterType: 'caller',
      displayName: 'Caller',
      description: 'A module that calls its vendor with the token the host made.',
      supportedTriggers: [],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated'],
      declaredCredentials: [declaration.name],
    },
    credentials: [declaration],
    create: (ctx: ModuleContext) => {
      const adapter: Adapter = {
        adapterType: 'caller',
        supportedTriggers: [],
        runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
        listEntryPoints: async () => {
          const fields = await ctx.credential.fields();
          seen.push(fields);
          await fetch(vendorUrl, { headers: { authorization: `Bearer ${fields.access_token}` } });
          return [];
        },
        describe: async () => null,
        resolveEntity: async () => ({ candidates: [] }),
        getFieldValue: async () => null,
        getRelated: async () => [],
        createRecord: async () => {
          throw new Error('not used');
        },
        updateRecord: async () => {
          throw new Error('not used');
        },
        deleteRecord: async () => {
          throw new Error('not used');
        },
      };
      return adapter;
    },
  });
  try {
    const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [caller] });
    const [declared] = host.tokenDeclarationOf(caller, { oauthTokenUrl: tokens.url });
    await host.connect('acme', {
      name: declaration.name,
      module: caller,
      credential: { client_email: 'robot@example.test', private_key: KEY, oauth_token_url: tokens.url, ...declared!.fields },
    });
    await host.catalog('acme');
    expect(requests.map((request) => request.authorization)).toEqual(['Bearer ya29.minted-1']);
    expect(tokens.statements[0]!.claims.scope).toBe(scope);
    expect(tokens.statements[0]!.verifies).toBe(true);
    expect(Object.keys(seen[0]!)).not.toContain('private_key');
    expectNoKey(JSON.stringify([seen, requests]));
  } finally {
    await new Promise<void>((closed) => vendor.close(() => closed()));
  }
});

test('a credential with no pin, made before the pin existed, is refused by name and nothing is signed', async () => {
  const signer = signerModule([]);
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  await host.connect('acme', { name: 'gsa', module: signer, credential: { client_email: 'robot@example.test', private_key: KEY, oauth_token_url: tokens.url } });
  const refused = await host.catalog('acme').then(() => 'answered', (error: unknown) => String(error));
  expect(refused).toContain('TOKEN_DECLARATION_CHANGED: credential "gsa" has no pinned token declaration; store the digest tokenDeclarationOf(@test/signer) answers in its lf_token_declaration field');
  expect(tokens.statements).toHaveLength(0);
  expectNoKey(refused);
});

test('a tenant credential carrying an oauth_token_url is refused by name when the program did not switch overrides on, and nothing is signed or requested', async () => {
  const signer = signerModule([]);
  const on = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  const credential = pinnedCredential(on, signer);
  const host = createEmbeddedHost({ modules: [signer] });
  expect(() => host.tokenDeclarationOf(signer, { oauthTokenUrl: tokens.url })).toThrow(`the credential's oauth_token_url is not accepted on this host`);
  await host.connect('acme', { name: 'gsa', module: signer, credential });
  const refused = await host.catalog('acme').then(() => 'answered', (error: unknown) => String(error));
  expect(refused).toContain(`the credential's oauth_token_url is not accepted on this host`);
  expect(refused).toContain('allowTokenAddressOverride');
  expect(tokens.statements).toHaveLength(0);
  expectNoKey(refused);
});

test('two tenants with credentials of one name mint two tokens', async () => {
  const seen: CredentialFields[] = [];
  const signer = signerModule(seen);
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  for (const tenant of ['acme', 'globex']) await host.connect(tenant, { name: 'gsa', module: signer, credential: pinnedCredential(host, signer, { client_email: `robot@${tenant}.test` }) });
  await host.catalog('acme');
  await host.catalog('globex');
  expect(tokens.statements.map((statement) => statement.claims.iss)).toEqual(['robot@acme.test', 'robot@globex.test']);
  expect(seen.map((fields) => fields.access_token)).toEqual(['ya29.minted-1', 'ya29.minted-2']);
});

test('the token is written back to the vault and used until its end: a second call makes no exchange', async () => {
  const seen: CredentialFields[] = [];
  const signer = signerModule(seen);
  const vault = createMemoryVault();
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer], secrets: vault });
  await host.connect('acme', { name: 'gsa', module: signer, credential: pinnedCredential(host, signer) });
  await host.catalog('acme');
  host.schemaChanged('acme');
  await host.catalog('acme');
  expect(tokens.statements).toHaveLength(1);
  expect(seen.map((fields) => fields.access_token)).toEqual(['ya29.minted-1', 'ya29.minted-1']);
  expect((await vault.resolve('acme/gsa'))?.fields.access_token).toBe('ya29.minted-1');
});

test('a private key in another field is refused at connect, naming the field and not the value', async () => {
  const signer = signerModule([]);
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  const refused = await host.connect('acme', { name: 'gsa', module: signer, credential: pinnedCredential(host, signer, { client_email: KEY }) }).then(() => 'stored', (error: unknown) => String(error));
  expect(refused).toBe('Error: PRIVATE_KEY_IN_FIELD: the field client_email holds a private key; @test/signer is sent every field but private_key');
});

test("Google's whole JSON key file in the key field keeps only the key and the email", async () => {
  const seen: CredentialFields[] = [];
  const signer = signerModule(seen);
  const vault = createMemoryVault();
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer], secrets: vault });
  const file = JSON.stringify({ type: 'service_account', project_id: 'p', private_key_id: 'k', private_key: KEY, client_email: 'robot@example.test' });
  const { client_email: _email, ...rest } = pinnedCredential(host, signer);
  await host.connect('acme', { name: 'gsa', module: signer, credential: { ...rest, private_key: file } });
  const stored = (await vault.resolve('acme/gsa'))!.fields;
  expect(stored.private_key).toBe(KEY);
  expect(stored.client_email).toBe('robot@example.test');
  expect(Object.values(stored).some((value) => value.includes('private_key_id'))).toBe(false);
  await host.catalog('acme');
  expect(tokens.statements[0]!.verifies).toBe(true);
});

test('a module cannot update a claim or address field', async () => {
  const signer = signerModule([], { update: { client_email: 'ceo@example.test' } });
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  await host.connect('acme', { name: 'gsa', module: signer, credential: pinnedCredential(host, signer) });
  await expect(host.catalog('acme')).rejects.toThrow(
    `CREDENTIAL_UPDATE_REFUSED: module "@test/signer" answered an update to its credential's client_email: listen-fire signs with them, and only the person who connected the credential sets them`,
  );
});

test('a claim naming the key is refused when the connection is built, and the module is never made', async () => {
  const declaration = structuredClone(shared.accepted[2].declaration);
  declaration.jwtBearer.claims = { iss: { field: 'private_key' } };
  const signer = signerModule([], { declaration });
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  await host.connect('acme', { name: 'gsa', module: signer, credential: { client_email: 'robot@example.test', private_key: KEY } });
  await expect(host.catalog('acme')).rejects.toThrow(
    'CREDENTIAL_DECLARATION_REFUSED: module "@test/signer": credentials.jwtBearer.claims.iss: names private_key, which is secret, the key or a field listen-fire keeps',
  );
  expect(tokens.statements).toHaveLength(0);
});

test('a module whose position arg names the key is refused when it is loaded, and nothing is signed', async () => {
  const signer = signerModule([], { positionArgs: [{ name: 'Private_Key', optionsFrom: 'Spreadsheet' }] });
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  expect(() => host.tokenDeclarationOf(signer, { oauthTokenUrl: tokens.url })).toThrow(
    'CREDENTIAL_DECLARATION_REFUSED: module "@test/signer": positionArgs: Private_Key names the key of the jwtBearer credential "gsa"',
  );
  await host.connect('acme', { name: 'gsa', module: signer, credential: { client_email: 'robot@example.test', private_key: KEY } });
  await expect(host.catalog('acme')).rejects.toThrow('positionArgs: Private_Key names the key of the jwtBearer credential "gsa"');
  expect(tokens.statements).toHaveLength(0);
});

test('a digest the Rust host pins for a package is the digest this host asks for', () => {
  const signer = signerModule([]);
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [{ module: signer, package: PINNED_BY_RUST.module }] });
  const [declared] = host.tokenDeclarationOf(signer, { oauthTokenUrl: PINNED_BY_RUST.override });
  expect(declared!.digest).toBe(PINNED_BY_RUST.digest);
  expect(declared!.fields).toEqual({ lf_token_declaration: PINNED_BY_RUST.digest, lf_token_key_field: 'private_key', lf_token_kept_fields: '[]' });
});

test('a package registered with a version range is approved without it, as listen-fire names it', () => {
  const signer = signerModule([]);
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [{ module: signer, package: `${PINNED_BY_RUST.module}@^1` }] });
  const [declared] = host.tokenDeclarationOf(signer, { oauthTokenUrl: PINNED_BY_RUST.override });
  expect(declared!.module).toBe(PINNED_BY_RUST.module);
  expect(declared!.digest).toBe(PINNED_BY_RUST.digest);
});

test.each(['access_token', 'expires_at', 'lf_token_attempted_at', 'lf_token_last_failure'])('a credential connected with %s is refused by name, and nothing is stored', async (field) => {
  const signer = signerModule([]);
  const host = createEmbeddedHost({ allowTokenAddressOverride: true, modules: [signer] });
  await expect(host.connect('acme', { name: 'gsa', module: signer, credential: pinnedCredential(host, signer, { [field]: 'x' }) })).rejects.toThrow(
    `the credential for connection "gsa" names ${field}, which this host writes itself on the jwtBearer credential of @test/signer`,
  );
});

test('a token setting that cannot be read refuses the host by name', () => {
  expect(() => createEmbeddedHost({ modules: [], tokenSettings: { LF_TOKEN_ATTEMPT_GAP_MS: 'soon' } })).toThrow('LF_TOKEN_ATTEMPT_GAP_MS="soon" is not a positive whole number');
});
