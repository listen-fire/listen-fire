// A project whose role is filled by an installed module: the example project, the module added by
// its written form from a fake registry and modules list, and lf.yaml's `core:` naming it.

import assert from 'node:assert/strict';
import { appendFileSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { project } from './example';
import { repositoryOf, startFakeModulesList } from './fake_modules_list';
import { startFakeRegistry } from './fake_registry';
import { lf } from './interactive';

export interface RoleModuleProject {
  dir: string;
  /** What every command run in the project is given: the modules list, and a cache folder of its own. */
  env: Record<string, string>;
  run(...args: string[]): Promise<{ code: number; out: string }>;
  close(): Promise<void>;
}

export async function roleModuleProject(options: { wasm: string; written: string; manifest: object; settings?: Record<string, string> }): Promise<RoleModuleProject> {
  const { wasm, written, manifest, settings } = options;
  const [role, name] = written.split('=');
  assert.ok(role !== undefined && name !== undefined, `${written} is written role=@scope/name`);
  const registry = await startFakeRegistry();
  const list = await startFakeModulesList();
  registry.push(repositoryOf(written), '1.0.0', { manifest: { version: '1.0.0', ...manifest }, wasm: readFileSync(wasm) });
  list.follow(written, registry, []);
  const close = async () => void (await Promise.all([registry.close(), list.close()]));
  const dir = project();
  const env = { LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(dir, '.cache') };
  const run = (...args: string[]) => lf(dir, args, { env }).done;
  try {
    const added = await run('add', written, '--yes');
    assert.equal(added.code, 0, added.out);
    appendFileSync(join(dir, 'lf.yaml'), `\ncore:\n  ${role}: "${name}"\n`);
    if (settings !== undefined) {
      const given = Object.entries(settings).flatMap(([setting, value]) => ['--setting', `${setting}=${value}`]);
      const connected = await run('connect', written, '--yes', ...given);
      assert.equal(connected.code, 0, connected.out);
    }
  } catch (failed) {
    await close();
    throw failed;
  }
  return { dir, env, run, close };
}
