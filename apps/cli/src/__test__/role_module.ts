// A project whose role is filled by an installed module: the example project, the module added by
// its written form from a fake registry and modules list, and lf.yaml's `core:` naming it.

import assert from 'node:assert/strict';
import { appendFileSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { z } from 'zod';

import { project } from './example';
import { repositoryOf, startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import { startFakeRegistry, type FakeRegistry } from './fake_registry';
import { TEST_ACCESS_KEY_ID, TEST_BUCKET, TEST_REGION, TEST_SECRET_ACCESS_KEY } from './fake_s3';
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
  /** The sentence the module's entry in the modules list holds when its manifest declares `reachesAnyHost`. */
  reachesAnyHost?: string;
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
  return withRoleModules(project(), modules, options);
}

/** `dir`, a project made elsewhere, with each of `modules` added and connected as `roleModulesProject`
 *  does. A `core:` block lf.yaml already has gains the modules' roles. */
export async function withRoleModules(dir: string, modules: RoleModule[], options: { added?: boolean; cacheDir?: string } = {}): Promise<RoleModuleProject> {
  const { added = true } = options;
  const registry = await startFakeRegistry();
  const list = await startFakeModulesList();
  const close = async () => void (await Promise.all([registry.close(), list.close()]));
  const env = { LF_MODULES_LIST: list.base, LF_CACHE_DIR: options.cacheDir ?? join(dir, '.cache') };
  const run = (...args: string[]) => lf(dir, args, { env }).done;
  try {
    for (const { wasm, written, manifest, listed, reachesAnyHost } of modules) {
      registry.push(repositoryOf(written), '1.0.0', { manifest: { version: '1.0.0', ...manifest }, wasm: readFileSync(wasm) });
      list.follow(written, registry, listed ?? [], reachesAnyHost === undefined ? {} : { reachesAnyHost });
    }
    if (!added) return { dir, env, run, close, registry, list };
    const core: string[] = [];
    for (const { written } of modules) {
      const [role, name] = written.split('=');
      assert.ok(role !== undefined && name !== undefined, `${written} is written role=@scope/name`);
      const addition = await run('add', written, '--yes');
      assert.equal(addition.code, 0, addition.out);
      core.push(`  ${role}: "${name}"`);
    }
    const yaml = join(dir, 'lf.yaml');
    const before = readFileSync(yaml, 'utf8');
    if (/^core:$/m.test(before)) writeFileSync(yaml, before.replace(/^core:$/m, `core:\n${core.join('\n')}`));
    else appendFileSync(yaml, `\ncore:\n${core.join('\n')}\n`);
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

/** limiter=@lf/postgres, built (`corepack pnpm build:component` in role-modules/limiter-postgres) before the tests and
 *  never by them, added from the fake registry with its package's `lf` as its manifest, and
 *  connected to `url` in `schema` (`connect: false` leaves it added and not connected).
 *  `tlsRoots` is the operator's certificate authorities, the install field `lf_tls_roots`. */
export async function postgresLimiterProject(
  url: string,
  options: { schema: string; cacheDir?: string; connect?: boolean; tlsRoots?: string },
): Promise<RoleModuleProject> {
  const wasm = join(LIMITER_POSTGRES, 'dist/limiter-postgres.wasm');
  assert.ok(existsSync(wasm), `${wasm} is not built: run corepack pnpm build:component in role-modules/limiter-postgres`);
  const { lf: declared } = LimiterPackage.parse(JSON.parse(readFileSync(join(LIMITER_POSTGRES, 'package.json'), 'utf8')));
  const manifest = { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, role: declared.role, capabilities: declared.capabilities };
  const settings: Record<string, string> = { url, schema: options.schema };
  if (options.tlsRoots !== undefined) settings.lf_tls_roots = options.tlsRoots;
  return roleModuleProject({ wasm, written: `${declared.role}=${declared.name}`, manifest, settings: options.connect === false ? undefined : settings, cacheDir: options.cacheDir });
}

const MODELS_ANTHROPIC = join(REPOSITORY, 'role-modules/models-anthropic');
const ModelsPackage = z.object({ lf: z.object({ name: z.string(), role: z.string(), component: z.string(), reaches: z.array(z.string()) }) });

/** One cache folder for every project of this test process that runs models=@lf/anthropic, so its
 *  file is compiled once. */
let modelsCache: string | undefined;

export interface AnthropicModels {
  /** The fake Messages API the module is pointed at (its install field `base_url_override`). */
  baseUrl?: string;
  apiKey?: string;
  /** `false` leaves the module added and not connected. */
  connect?: boolean;
  /** The hosts the module is lent in place of its package's (`[]`: none). */
  reaches?: string[];
}

/** models=@lf/anthropic (role-modules/models-anthropic, built before the tests and never by them),
 *  as `listen-fire add` takes it from the fake registry: its package's `lf` as its manifest, and
 *  connected with `apiKey` and the fake's address. */
export function anthropicModelsModule(options: AnthropicModels = {}): RoleModule {
  const { lf: declared } = ModelsPackage.parse(JSON.parse(readFileSync(join(MODELS_ANTHROPIC, 'package.json'), 'utf8')));
  const wasm = join(MODELS_ANTHROPIC, declared.component);
  assert.ok(existsSync(wasm), `${wasm} is not built: run corepack pnpm build:component in role-modules/models-anthropic`);
  const manifest = { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: options.reaches ?? declared.reaches, role: declared.role, capabilities: [] };
  const settings: Record<string, string> = { api_key: options.apiKey ?? 'test-key' };
  if (options.baseUrl !== undefined) settings.base_url_override = options.baseUrl;
  return { wasm, written: `${declared.role}=${declared.name}`, manifest, settings: options.connect === false ? undefined : settings, listed: declared.reaches };
}

/** `dir` with models=@lf/anthropic filling its models role before the repository's fake Messages API:
 *  every command that runs the module takes the returned `env`. */
export async function withAnthropicModels(dir: string, options: AnthropicModels = {}): Promise<RoleModuleProject> {
  modelsCache ??= mkdtempSync(join(tmpdir(), 'lf-models-cache-'));
  return withRoleModules(dir, [anthropicModelsModule(options)], { cacheDir: modelsCache });
}

const OCR_GEMINI = join(REPOSITORY, 'role-modules/ocr-gemini');

export interface GeminiOcr {
  /** The fake Gemini API the module is pointed at (its install field `base_url_override`). */
  baseUrl: string;
  apiKey?: string;
  /** More install settings, as `listen-fire connect --setting` takes them. */
  settings?: Record<string, string>;
}

/** ocr=@lf/gemini (role-modules/ocr-gemini, built before the tests and never by them), as
 *  `listen-fire add` takes it from the fake registry: its package's `lf` as its manifest, and
 *  connected with a key that is not real and the fake's address. */
export function geminiOcrModule(options: GeminiOcr): RoleModule {
  const { lf: declared } = ModelsPackage.parse(JSON.parse(readFileSync(join(OCR_GEMINI, 'package.json'), 'utf8')));
  const wasm = join(OCR_GEMINI, declared.component);
  assert.ok(existsSync(wasm), `${wasm} is not built: run corepack pnpm build:component in role-modules/ocr-gemini`);
  const manifest = { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, role: declared.role, capabilities: [] };
  const settings: Record<string, string> = { api_key: options.apiKey ?? 'test-key-not-real', base_url_override: options.baseUrl, ...options.settings };
  return { wasm, written: `${declared.role}=${declared.name}`, manifest, settings, listed: declared.reaches };
}

const FILES_S3 = join(REPOSITORY, 'role-modules/files-s3');
const FilesS3Package = z.object({ lf: z.object({ name: z.string(), role: z.string(), component: z.string(), reaches: z.array(z.string()), reachesAnyHost: z.string() }) });

export interface FilesS3 {
  /** The fake S3 the module is pointed at (its install field `base_url_override`). */
  baseUrl: string;
  /** More install settings, as `listen-fire connect --setting` takes them; they replace the defaults named here. */
  settings?: Record<string, string>;
}

/** files=@lf/s3 (role-modules/files-s3, built before the tests and never by them), as `listen-fire add`
 *  takes it from the fake registry: its package's `lf` as its manifest, and connected with made up
 *  keys, the bucket and region the fake S3 checks, and the fake's address. */
export function filesS3Module(options: FilesS3): RoleModule {
  const { lf: declared } = FilesS3Package.parse(JSON.parse(readFileSync(join(FILES_S3, 'package.json'), 'utf8')));
  const wasm = join(FILES_S3, declared.component);
  assert.ok(existsSync(wasm), `${wasm} is not built: run corepack pnpm build:component in role-modules/files-s3`);
  const manifest = { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, reachesAnyHost: declared.reachesAnyHost, role: declared.role, capabilities: [] };
  const settings: Record<string, string> = {
    bucket: TEST_BUCKET,
    region: TEST_REGION,
    access_key_id: TEST_ACCESS_KEY_ID,
    secret_access_key: TEST_SECRET_ACCESS_KEY,
    base_url_override: options.baseUrl,
    ...options.settings,
  };
  return { wasm, written: `${declared.role}=${declared.name}`, manifest, settings, listed: declared.reaches, reachesAnyHost: declared.reachesAnyHost };
}
