// A component that declares a `jwtBearer` credential is held to listen-fire's
// rules when this host reads its manifest: its token address's host must be
// among the hosts its package lists, and a package that may reach any host
// cannot declare one. Run against listen-fire's declarer fixture, which
// declares a Google service account as a `jwtBearer` credential when no base
// URL is lent to it.

import { execFile } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

import { loadComponentModule } from '../component_host';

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
