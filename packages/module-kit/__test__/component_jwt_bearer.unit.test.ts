// A component that declares a `jwtBearer` credential is held to listen-fire's
// rules when this host reads its manifest: its token address's host must be
// among the hosts its package lists, and a package that may reach any host
// cannot declare one. Run against listen-fire's declarer fixture, which
// declares a Google service account as a `jwtBearer` credential when no base
// URL is lent to it.

import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

import { DEFAULT_TOKEN_SETTINGS } from 'module-runtime/secrets/jwt_bearer';

import { loadComponentModule } from '../component_host';
import type { CredentialFields, ModuleCredential } from '../define';
import { refusingFiles, refusingKv } from '../in_process';
import { adapterInProcess } from '../in_process_adapter';

jest.setTimeout(180_000);

let declarer: string;

beforeAll(async () => {
  // Built in a child process: the build is an ES module, which jest does not load.
  const build = path.join(__dirname, '../../../crates/module-component/tests/fixture/declarer/build.mjs');
  const { stdout } = await promisify(execFile)(process.execPath, [build]);
  declarer = stdout.trim();
});

test('a component given no list of the hosts it reaches cannot declare a jwtBearer credential', async () => {
  await expect(loadComponentModule(declarer)).rejects.toThrow(
    `CREDENTIAL_DECLARATION_REFUSED: module "declarer": credentials.kind: listen-fire was given no list of the hosts declarer reaches, so it cannot hold a jwtBearer credential's token address to it`,
  );
});

test('the token host must be among the hosts the package lists', async () => {
  await expect(loadComponentModule(declarer, { reaches: ['api.example.com'] })).rejects.toThrow(
    'CREDENTIAL_DECLARATION_REFUSED: module "declarer": credentials.jwtBearer.tokenAddress: oauth2.googleapis.com is not among the hosts declarer lists',
  );
  const loaded = await loadComponentModule(declarer, { reaches: ['oauth2.googleapis.com'] });
  expect(loaded.credentials.map((credential) => credential.kind)).toEqual(['jwtBearer']);
});

test('a package that may reach any host cannot declare a jwtBearer credential, whose token it would be sent', async () => {
  await expect(loadComponentModule(declarer, { reaches: ['oauth2.googleapis.com'], reachesAnyHost: true })).rejects.toThrow(
    'CREDENTIAL_DECLARATION_REFUSED: module "declarer": credentials.kind: declarer may reach any host, so it cannot declare a jwtBearer credential, whose token it would be sent',
  );
});

test('a package that names an address field cannot declare a jwtBearer credential, whose token it would be sent to an address its user typed', async () => {
  await expect(loadComponentModule(declarer, { reaches: ['oauth2.googleapis.com'], addressField: 'url' })).rejects.toThrow(
    'CREDENTIAL_DECLARATION_REFUSED: module "declarer": credentials.kind: declarer may reach the address its user types in its credential field "url", so it cannot declare a jwtBearer credential, whose token it would be sent',
  );
});

test('the numbers a declaration is held to are the embedding program\'s, not the defaults', async () => {
  // The declarer's statement lasts 300 seconds; an `iat` set back by 300 would end every statement before it is made.
  const reaches = ['oauth2.googleapis.com'];
  await expect(loadComponentModule(declarer, { reaches, tokenSettings: { ...DEFAULT_TOKEN_SETTINGS, backdateSeconds: 300 } })).rejects.toThrow(
    'credentials.jwtBearer.statementSeconds: 300 is not more than LF_TOKEN_BACKDATE_SECONDS (300)',
  );
  expect((await loadComponentModule(declarer, { reaches, tokenSettings: { ...DEFAULT_TOKEN_SETTINGS, backdateSeconds: 299 } })).credentials).toHaveLength(1);
});

// ── One call through the component host ─────────────────────────────────────

const KEY = '-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n-----END PRIVATE KEY-----\n';
const HELD = {
  client_email: 'robot@example.test',
  private_key: KEY,
  access_token: 'ya29.minted',
  expires_at: '2999-01-01T00:00:00.000Z',
  lf_token_declaration: 'digest',
  lf_token_key_field: 'private_key',
  lf_token_kept_fields: '[]',
  lf_token_attempted_at: '2026-12-20T10:00:00.000Z',
  lf_token_last_failure: 'an earlier failure',
};

/** One call of the declarer, which answers what it was sent, over a credential that holds everything in `HELD`. */
async function callWith(settings: Record<string, string> = {}) {
  const definition = await loadComponentModule(declarer, { reaches: ['oauth2.googleapis.com'] });
  const stored = new Map(Object.entries(HELD));
  const updates: CredentialFields[] = [];
  const credential: ModuleCredential = {
    name: 'gsa',
    fields: async () => Object.fromEntries(stored),
    update: async (fields) => {
      updates.push(fields);
    },
  };
  const quiet = () => undefined;
  const { adapter } = adapterInProcess(definition, {
    tenant: 't',
    credential,
    log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
    files: refusingFiles('no files here'),
    kv: refusingKv('no kv here'),
    validateResults: true,
    constructionArgs: settings,
  });
  return { answered: adapter.listEntryPoints(), updates };
}

test('a call sends the module the token, never the key nor an lf_token_ field', async () => {
  const { answered, updates } = await callWith({ echo: 'yes' });
  await answered;
  const seen: unknown = JSON.parse(updates[0]?.seen ?? 'null');
  expect(seen).toEqual({ name: 'gsa', fields: { client_email: 'robot@example.test', access_token: 'ya29.minted', expires_at: '2999-01-01T00:00:00.000Z' } });
});

test.each(['private_key', 'Private_Key', 'client_email', 'access_token', 'expires_at', 'oauth_token_url', 'lf_token_declaration', 'lf_token_key_field', 'lf_token_kept_fields', 'lf_token_attempted_at', 'lf_token_last_failure'])(
  'a module that answers an update to %s is refused by name, and nothing is stored',
  async (field) => {
    const { answered, updates } = await callWith({ update: JSON.stringify({ [field]: 'x' }) });
    await expect(answered).rejects.toThrow(
      `CREDENTIAL_UPDATE_REFUSED: module "declarer" answered an update to its credential's ${field}: listen-fire signs with them, and only the person who connected the credential sets them`,
    );
    expect(updates).toEqual([]);
  },
);

test('an update to a field the signing does not read is stored', async () => {
  const { answered, updates } = await callWith({ update: JSON.stringify({ note: 'x' }) });
  await answered;
  expect(updates).toEqual([{ note: 'x' }]);
});
