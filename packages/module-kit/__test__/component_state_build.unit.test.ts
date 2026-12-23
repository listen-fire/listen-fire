// The kit's build picks the world from what a module declares it keeps
// (`lf.capabilities`): a module that keeps state is built against
// `adapter-component-state`, which imports the call's handle and exports only
// the scoped adapter.

import { execFile } from 'node:child_process';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { promisify } from 'node:util';

jest.setTimeout(180_000);

const run = promisify(execFile);

// The build is an ES module, which jest does not load, so it runs in a child process.
async function worldFor(capabilities: unknown): Promise<{ world: string } | { error: string }> {
  const script = `
    import { worldFor } from ${JSON.stringify(path.join(__dirname, '../component/build.mjs'))};
    try { console.log(JSON.stringify({ world: worldFor(${JSON.stringify(capabilities)}) })); }
    catch (error) { console.log(JSON.stringify({ error: error.message })); }
  `;
  const { stdout } = await run(process.execPath, ['--input-type=module', '-e', script]);
  return JSON.parse(stdout);
}

test('the world follows the declared capabilities', async () => {
  expect(await worldFor(undefined)).toEqual({ world: 'adapter-component' });
  expect(await worldFor([])).toEqual({ world: 'adapter-component' });
  expect(await worldFor(['state'])).toEqual({ world: 'adapter-component-state' });
  expect(await worldFor(['files'])).toEqual({ world: 'adapter-component-files' });
  expect(await worldFor(['state', 'files'])).toEqual({ world: 'adapter-component-state-files' });
  expect(await worldFor(['files', 'state'])).toEqual({ world: 'adapter-component-state-files' });
  expect(await worldFor(['models'])).toEqual({ world: 'adapter-component-models' });
  expect(await worldFor(['state', 'models'])).toEqual({ world: 'adapter-component-state-models' });
  expect(await worldFor(['files', 'models'])).toEqual({ world: 'adapter-component-files-models' });
  expect(await worldFor(['models', 'files', 'state'])).toEqual({ world: 'adapter-component-state-files-models' });
  expect(await worldFor(['connect'])).toEqual({ error: 'lf.capabilities names "connect", which this module kit does not build (it builds: state, files, models)' });
  expect(await worldFor(['state', 'connect'])).toEqual({ error: 'lf.capabilities names "connect", which this module kit does not build (it builds: state, files, models)' });
});

test('a capabilities value that is not a list, or repeats a name, is refused by name', async () => {
  expect(await worldFor('state')).toEqual({ error: 'lf.capabilities must be a list of capability names, for example ["state"]; it is "state"' });
  expect(await worldFor({ state: true })).toEqual({ error: 'lf.capabilities must be a list of capability names, for example ["state"]; it is {"state":true}' });
  expect(await worldFor(['state', 'state'])).toEqual({ error: 'lf.capabilities names "state" more than once' });
});

test('a component built with the state capability imports the handle and exports the scoped adapter only', async () => {
  const { stdout } = await run(process.execPath, [path.join(__dirname, 'fixtures/stater/build.mjs')]);
  const built: { path: string; bytes: number } = JSON.parse(stdout);
  const bytes = readFileSync(built.path).toString('latin1');
  expect(bytes).toContain('lf:module/call-scope@0.1.0');
  expect(bytes).toContain('lf:module/scoped-adapter@0.1.0');
  expect(bytes).not.toContain('lf:module/adapter@0.1.0');
});
