// A project whose role is filled by an installed module: the example project, the module added by
// its written form from a fake registry and modules list, and lf.yaml's `core:` naming it.

import assert from 'node:assert/strict';
import { appendFileSync, existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { z } from 'zod';

import { project } from './example';
import { repositoryOf, startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry } from './fake_registry';
import { lf } from './interactive';

export interface RoleModuleProject {
  dir: string;
  /** What every command run in the project is given: the modules list, and a cache folder of its own. */
  env: Record<string, string>;
  run(...args: string[]): Promise<{ code: number; out: string }>;
  close(): Promise<void>;
  /** What the commands asked of the registry and the modules list. */
  registry: FakeRegistry;
  list: FakeModulesList;
}

/** One installed module of a project: its file, its written form, the manifest the registry holds,
 *  and the settings `connect` is given (none: added, not connected). */
export interface RoleModule {
  wasm: string;
  written: string;
  manifest: object;
  settings?: Record<string, string>;
  /** The hosts the module's entry in the modules list allows (none by default). */
  listed?: string[];
}

/** `added: false` leaves the module unadded and lf.yaml as it was: a project that has not run `listen-fire add`.
 *  `cacheDir` is shared by projects that run one module, so its file is compiled once. */
export async function roleModuleProject(options: RoleModule & { added?: boolean; cacheDir?: string }): Promise<RoleModuleProject> {
  const { added = true, cacheDir, ...module } = options;
  return roleModulesProject([module], { added, cacheDir });
}

/** The example project with each of `modules` added from one fake registry and modules list, named
 *  under lf.yaml's `core:` by its role, and connected with its settings. */
export async function roleModulesProject(modules: RoleModule[], options: { added?: boolean; cacheDir?: string } = {}): Promise<RoleModuleProject> {
  const { added = true } = options;
  const registry = await startFakeRegistry();
  const list = await startFakeModulesList();
  for (const { wasm, written, manifest, listed } of modules) {
    registry.push(repositoryOf(written), '1.0.0', { manifest: { version: '1.0.0', ...manifest }, wasm: readFileSync(wasm) });
    list.follow(written, registry, listed ?? []);
  }
  const close = async () => void (await Promise.all([registry.close(), list.close()]));
  const dir = project();
  const env = { LF_MODULES_LIST: list.base, LF_CACHE_DIR: options.cacheDir ?? join(dir, '.cache') };
  const run = (...args: string[]) => lf(dir, args, { env }).done;
  try {
    if (!added) return { dir, env, run, close, registry, list };
    const core: string[] = [];
    for (const { written } of modules) {
      const [role, name] = written.split('=');
      assert.ok(role !== undefined && name !== undefined, `${written} is written role=@scope/name`);
      const addition = await run('add', written, '--yes');
      assert.equal(addition.code, 0, addition.out);
      core.push(`  ${role}: "${name}"`);
    }
    appendFileSync(join(dir, 'lf.yaml'), `\ncore:\n${core.join('\n')}\n`);
    for (const { written, settings } of modules) {
      if (settings === undefined) continue;
      const given = Object.entries(settings).flatMap(([setting, value]) => ['--setting', `${setting}=${value}`]);
      const connected = await run('connect', written, '--yes', ...given);
      assert.equal(connected.code, 0, connected.out);
    }
  } catch (failed) {
    await close();
    throw failed;
  }
  return { dir, env, run, close, registry, list };
}

const REPOSITORY = resolve(__dirname, '../../../..');
const LIMITER_POSTGRES = join(REPOSITORY, 'role-modules/limiter-postgres');

/** The module's package `lf`, as `listen-fire publish` reads it. */
const LimiterPackage = z.object({ lf: z.object({ name: z.string(), role: z.string(), capabilities: z.array(z.string()), reaches: z.array(z.string()) }) });

/** limiter=@lf/postgres, built (node role-modules/limiter-postgres/build.mjs) before the tests and
 *  never by them, added from the fake registry with its package's `lf` as its manifest, and
 *  connected to `url` in `schema` (`connect: false` leaves it added and not connected).
 *  `tlsRoots` is the operator's certificate authorities, the install field `lf_tls_roots`. */
export async function postgresLimiterProject(
  url: string,
  options: { schema: string; cacheDir?: string; connect?: boolean; tlsRoots?: string },
): Promise<RoleModuleProject> {
  const wasm = join(LIMITER_POSTGRES, 'limiter-postgres.wasm');
  assert.ok(existsSync(wasm), `${wasm} is not built: run node role-modules/limiter-postgres/build.mjs`);
  const { lf: declared } = LimiterPackage.parse(JSON.parse(readFileSync(join(LIMITER_POSTGRES, 'package.json'), 'utf8')));
  const manifest = { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, role: declared.role, capabilities: declared.capabilities };
  const settings: Record<string, string> = { url, schema: options.schema };
  if (options.tlsRoots !== undefined) settings.lf_tls_roots = options.tlsRoots;
  return roleModuleProject({ wasm, written: `${declared.role}=${declared.name}`, manifest, settings: options.connect === false ? undefined : settings, cacheDir: options.cacheDir });
}
