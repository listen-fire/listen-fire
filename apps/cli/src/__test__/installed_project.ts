// A project `listen-fire install` has written, for tests that load what it wrote: each built module folder
// is published to an in-memory registry by `listen-fire modules publish`, listed in a fake modules list,
// added by `add`, and installed with `install --frozen` into a clean copy of the project, as on another machine.

import assert from 'node:assert/strict';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';

import { startFakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry } from './fake_registry';
import { lf } from './interactive';
import { ok, within } from './step_helpers';

// Reading what a module states of itself needs its process; a test that forbids module processes for its runs (no_module_process.ts) still reads this one way.
const SERVE_MODULE = resolve(__dirname, '../../../../packages/module-kit/bin/serve-module.cjs');

/** Long and unlike anything else printed, so finding it in the output can only be a leak. */
export const PUBLISH_TOKEN = 'airtable-publish-token-3b8e1f6d40';

export interface Published {
  out: string;
  /** The protocol minor the module states of itself, as `modules show` reads it from the bundled module. */
  stated: number;
}

/** Publishes a copy of a built module folder holding only what the command reads, then reports what the module states of itself. The registry repository is `listen-fire/modules/<the folder's name>`. */
export async function publishModule(registry: FakeRegistry, options: { folder: string; name: string; workDir: string; env: Record<string, string> }): Promise<Published> {
  const { folder: built, name } = options;
  const copy = mkdtempSync(join(tmpdir(), 'lf-module-folder-'));
  try {
    mkdirSync(join(copy, 'dist'));
    cpSync(join(built, 'package.json'), join(copy, 'package.json'));
    for (const file of readdirSync(join(built, 'dist')).filter((found) => found.endsWith('.wasm'))) cpSync(join(built, 'dist', file), join(copy, 'dist', file));
    const port = registry.address.split(':')[1] ?? '';
    const env = { ...options.env, [`LF_REGISTRY_TOKEN_127_0_0_1___${port}`]: PUBLISH_TOKEN };
    const running = lf(options.workDir, ['modules', 'publish', copy, '--to', `${registry.address}/listen-fire/modules/${basename(built)}`], { env });
    const { code, out: published } = await within('modules publish', running.done).catch((e: unknown) => {
      running.stop();
      throw e;
    });
    // Checked before the exit code, so a publish that fails is checked too.
    const credentials = Buffer.from(`listen-fire:${PUBLISH_TOKEN}`).toString('base64');
    assert.ok(!published.includes(PUBLISH_TOKEN) && !published.includes(credentials), `the token was printed:\n${published}`);
    assert.equal(code, 0, published);

    const shown = await ok('modules show', lf(options.workDir, ['modules', 'show', name, '--json'], { env: { ...options.env, LF_MODULES_DIR: resolve(built, '..'), LF_SERVE_MODULE: SERVE_MODULE } }));
    const parsed: unknown = JSON.parse(shown);
    if (typeof parsed !== 'object' || parsed === null || !('protocolMinor' in parsed) || typeof parsed.protocolMinor !== 'number') {
      throw new Error(`modules show states no protocolMinor: ${shown}`);
    }
    return { out: published, stated: parsed.protocolMinor };
  } finally {
    rmSync(copy, { recursive: true, force: true });
  }
}

export interface InstalledProjectModule {
  /** The built module's folder, such as `modules/airtable`. */
  folder: string;
  /** What `add` is given: `@lf/airtable@0.18`. */
  spec: string;
  /** The hosts its package.json lists in `lf.reaches`. */
  hosts: readonly string[];
  role?: string;
}

export interface InstalledProject {
  /** The clean project: `lf.yaml`, `lf.lock` and `lf-modules/` as `install --frozen` wrote them. */
  dir: string;
  lfModules: string;
  registry: FakeRegistry;
  close(): Promise<void>;
}

/** The name in a spec: `@lf/airtable@0.18` is `@lf/airtable`. */
function nameOf(spec: string): string {
  const at = spec.lastIndexOf('@');
  return at > 0 ? spec.slice(0, at) : spec;
}

export async function installedProject(input: { modules: readonly InstalledProjectModule[]; env: Record<string, string> }): Promise<InstalledProject> {
  const registry = await startFakeRegistry({ pushPassword: PUBLISH_TOKEN });
  const list = await startFakeModulesList();
  const made: string[] = [];
  const close = async () => {
    await registry.close();
    await list.close();
    for (const folder of made) rmSync(folder, { recursive: true, force: true });
  };
  try {
    const parent = mkdtempSync(join(tmpdir(), 'lf-installed-project-'));
    const noBundled = mkdtempSync(join(tmpdir(), 'lf-no-bundled-modules-'));
    made.push(parent, noBundled);
    const env = { ...input.env, LF_MODULES_DIR: noBundled, LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') };
    await ok('init', lf(parent, ['init', 'proj'], { env }));
    const source = join(parent, 'proj');
    for (const module of input.modules) {
      const name = nameOf(module.spec);
      list.follow(module.role === undefined ? name : `${module.role}=${name}`, registry, [...module.hosts]);
      await publishModule(registry, { folder: module.folder, name, workDir: source, env });
    }
    for (const module of input.modules) await ok('add', lf(source, ['add', module.spec, '--yes'], { env }));

    const clean = join(mkdtempSync(join(tmpdir(), 'lf-installed-clean-')), 'proj');
    made.push(join(clean, '..'));
    mkdirSync(clean, { recursive: true });
    for (const name of ['lf.yaml', 'lf.lock']) cpSync(join(source, name), join(clean, name));
    // A fresh cache, as on another machine: install fetches from the registry.
    const filesBefore = registry.requests.filter((r) => r.path.includes('/blobs/')).length;
    await ok('install --frozen', lf(clean, ['install', '--frozen'], { env: { ...env, LF_CACHE_DIR: join(clean, '..', 'cache') } }));
    assert.ok(registry.requests.filter((r) => r.path.includes('/blobs/')).length > filesBefore, 'the clean install fetched the file from the registry');
    return { dir: clean, lfModules: join(clean, 'lf-modules'), registry, close };
  } catch (error) {
    await close();
    throw error;
  }
}

/** The text of `lf.lock` in a project. */
export function lockTextOf(project: { dir: string }): string {
  return readFileSync(join(project.dir, 'lf.lock'), 'utf8');
}
