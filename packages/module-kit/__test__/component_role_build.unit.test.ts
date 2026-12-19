// The kit's build picks the world from the role a module fills (`lf.role`) when
// it names one, else from what it keeps (`lf.capabilities`). A module that
// fills the models, judge, ocr, wake or files role is built against that role's world:
// it exports the role's interface and imports what an adapter is lent (the
// module runtime's `role` test reads the built components' exports and imports).

import { execFile } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { promisify } from 'node:util';

jest.setTimeout(180_000);

const run = promisify(execFile);

// The build is an ES module, which jest does not load, so it runs in a child process.
async function worldOf(manifest: unknown): Promise<{ world: string } | { error: string }> {
  const script = `
    import { worldOf } from ${JSON.stringify(path.join(__dirname, '../component/build.mjs'))};
    try { console.log(JSON.stringify({ world: worldOf(${JSON.stringify(manifest)}) })); }
    catch (error) { console.log(JSON.stringify({ error: error.message })); }
  `;
  const { stdout } = await run(process.execPath, ['--input-type=module', '-e', script]);
  return JSON.parse(stdout);
}

test('a module that names a role is built against that role', async () => {
  expect(await worldOf({ role: 'models' })).toEqual({ world: 'models-component' });
  expect(await worldOf({ role: 'judge' })).toEqual({ world: 'judge-component' });
});

test('a module that names no role is built from what it keeps, as before', async () => {
  expect(await worldOf({})).toEqual({ world: 'adapter-component' });
  expect(await worldOf({ capabilities: ['state'] })).toEqual({ world: 'adapter-component-state' });
});

test('a role the kit does not build fails the build and names the roles it builds', async () => {
  expect(await worldOf({ role: 'store' })).toEqual({ error: 'lf.role names "store", which this module kit does not build (it builds: models, judge, ocr, wake, files)' });
  expect(await worldOf({ role: 'limiter' })).toEqual({ error: 'lf.role names "limiter", which this module kit does not build (it builds: models, judge, ocr, wake, files)' });
  expect(await worldOf({ role: ['models'] })).toEqual({ error: 'lf.role must be the name of one role, for example "models"; it is ["models"]' });
});

test('a role module keeps no state', async () => {
  expect(await worldOf({ role: 'models', capabilities: ['state'] })).toEqual({
    error: 'lf.role "models" declares lf.capabilities ["state"]: a module that fills a role declares at most ["models"], and keeps no state',
  });
});

test('a judge that declares models is built to ask the models role, and no other module is', async () => {
  expect(await worldOf({ role: 'judge', capabilities: ['models'] })).toEqual({ world: 'judge-component-models' });
  expect(await worldOf({ role: 'models', capabilities: ['models'] })).toEqual({
    error: 'lf.role "models" cannot declare lf.capabilities ["models"]: only a module that fills the judge role asks the models role',
  });
  expect(await worldOf({ capabilities: ['models'] })).toEqual({ error: 'lf.capabilities names "models", which only a module that fills the judge role declares' });
  expect(await worldOf({ role: 'judge', capabilities: ['models', 'state'] })).toEqual({
    error: 'lf.role "judge" declares lf.capabilities ["models","state"]: a module that fills a role declares at most ["models"], and keeps no state',
  });
});

test.each(['ocr', 'wake', 'files'])('the %s role has its own world, and no module that fills it asks the models role', async (role) => {
  expect(await worldOf({ role })).toEqual({ world: `${role}-component` });
  expect(await worldOf({ role, capabilities: ['models'] })).toEqual({
    error: `lf.role "${role}" cannot declare lf.capabilities ["models"]: only a module that fills the judge role asks the models role`,
  });
  expect(await worldOf({ role, capabilities: ['state'] })).toEqual({
    error: `lf.role "${role}" declares lf.capabilities ["state"]: a module that fills a role declares at most ["models"], and keeps no state`,
  });
});

test.each(['ocr', 'wake', 'files'])('a module built for the %s role exports that role\'s interface and no other', async (role) => {
  const { stdout } = await run(process.execPath, ['--input-type=module', '-e', `
    import { buildRoleEcho } from ${JSON.stringify(path.join(__dirname, 'fixtures/role-echoes/build.mjs'))};
    console.log(await buildRoleEcho(${JSON.stringify(role)}));
  `]);
  const bytes = (await readFile(stdout.trim())).toString('latin1');
  expect(bytes).toContain(`lf:module/${role}@0.1.0`);
  for (const other of ['models', 'judge', 'limiter', 'adapter', 'scoped-adapter', ...['ocr', 'wake', 'files'].filter((each) => each !== role)]) {
    expect(bytes).not.toContain(`lf:module/${other}@0.1.0`);
  }
});
