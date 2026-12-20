// A component that declares a `jwtBearer` credential is refused by name when
// this host reads its manifest: this host does not make the credential's
// token yet, so it would have to hand the module the key. Run against
// listen-fire's declarer fixture, which declares a Google service account as
// a `jwtBearer` credential when no base URL is lent to it.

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

test('a jwtBearer credential is refused by name when the manifest is read', async () => {
  await expect(loadComponentModule(declarer)).rejects.toThrow(
    'module "declarer" declares credential "gsa" of kind jwtBearer: this host cannot hold a credential of kind jwtBearer yet',
  );
});
