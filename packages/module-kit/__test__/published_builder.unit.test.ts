import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';
import { z } from 'zod';

const { PACKAGES } = require('../../../scripts/build-packages.cjs');

const Manifest = z.object({
  dependencies: z.record(z.string(), z.string()).optional(),
  devDependencies: z.record(z.string(), z.string()),
  peerDependencies: z.record(z.string(), z.string()),
  peerDependenciesMeta: z.record(z.string(), z.object({ optional: z.boolean().optional() })),
  publishConfig: z.object({ bin: z.record(z.string(), z.string()) }),
});
const DevOnly = z.object({ devDependencies: z.record(z.string(), z.string()) });

const read = (relative: string): unknown => JSON.parse(readFileSync(join(__dirname, '../../..', relative), 'utf8'));
const manifest = Manifest.parse(read('packages/module-kit/package.json'));
const TOOLS = ['esbuild', 'componentize-qjs'];

test('the builder and its world are in the tarball', () => {
  const kit = PACKAGES.find((p: { dir: string }) => p.dir === 'packages/module-kit');
  const wit = readdirSync(join(__dirname, '../wit'), { recursive: true }).map(String).filter((f) => f.endsWith('.wit'));
  expect(wit.length).toBeGreaterThan(0);
  for (const file of wit) expect(kit.assets.some((pattern: RegExp) => pattern.test(`wit/${file}`))).toBe(true);
  expect(manifest.publishConfig.bin['lf-build-component']).toBe('dist/component/build.mjs');
});

test('the builder runs as a program', () => {
  const builder = join(__dirname, '../component/build.mjs');
  expect(readFileSync(builder, 'utf8').split('\n')[0]).toBe('#!/usr/bin/env node');
  expect(statSync(builder).mode & 0o111).not.toBe(0);
});

test('the build tools are optional peers of the kit, so a host that only runs modules installs neither', () => {
  for (const tool of TOOLS) {
    expect(manifest.peerDependencies[tool]).toBe(`^${manifest.devDependencies[tool]}`);
    expect(manifest.peerDependenciesMeta[tool]?.optional).toBe(true);
    expect(manifest.dependencies?.[tool]).toBeUndefined();
  }
});

test('each module in this repository that builds a component lists the tools at the kit versions', () => {
  for (const module of ['modules/airtable', 'test-modules/pipedrive']) {
    const { devDependencies } = DevOnly.parse(read(`${module}/package.json`));
    for (const tool of TOOLS) expect(`${module} ${tool} ${devDependencies[tool]}`).toBe(`${module} ${tool} ${manifest.devDependencies[tool]}`);
  }
});

test('the builder names a missing tool and the command that adds it, before any work', () => {
  // NODE_PATH is cleared because pnpm sets it to this workspace's modules.
  // A copy of the builder beside a manifest, in a folder where neither tool resolves.
  const kit = mkdtempSync(join(tmpdir(), 'lf-kit-'));
  try {
    mkdirSync(join(kit, 'component'));
    copyFileSync(join(__dirname, '../component/build.mjs'), join(kit, 'component/build.mjs'));
    writeFileSync(join(kit, 'package.json'), JSON.stringify({ name: 'kit', peerDependencies: { esbuild: '^1.2.3', 'componentize-qjs': '^4.5.6' } }));
    const run = spawnSync(process.execPath, [join(kit, 'component/build.mjs'), kit], { encoding: 'utf8', env: { ...process.env, NODE_PATH: '' } });
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain(
      'lf-build-component needs esbuild and componentize-qjs, which this package does not have. The module kit uses them only to build a module. ' +
        'Add them to the module\'s development dependencies: "esbuild@^1.2.3" and "componentize-qjs@^4.5.6". ' +
        'With npm: npm install --save-dev "esbuild@^1.2.3" "componentize-qjs@^4.5.6"',
    );
  } finally {
    rmSync(kit, { recursive: true, force: true });
  }
});

// The published kit is CommonJS, so its files require the host's interfaces;
// a module's own CommonJS helper may too. Each shape must reach the same
// function: the component's top level checks it as it builds. A require that
// runs only when a function is called still becomes an import at the top of
// the bundle, since esbuild hoists every import of an outside name.
test('a module whose CommonJS file requires a host interface builds, and the interface stays an import', () => {
  const dir = mkdtempSync(join(tmpdir(), 'lf-requires-host-'));
  try {
    writeFileSync(join(dir, 'package.json'), JSON.stringify({ name: 'requires-host', lf: { component: 'dist/requires-host.wasm' } }));
    writeFileSync(join(dir, 'helper.cjs'), "const host = require('lf:module/host@0.1.0');\nexports.hostLog = host.log;\n");
    writeFileSync(join(dir, 'later.cjs'), "exports.elapsed = () => require('wasi:clocks/monotonic-clock@0.3.0').now();\n");
    writeFileSync(
      join(dir, 'component.ts'),
      [
        "import { log } from 'lf:module/host@0.1.0';",
        "import * as host from 'lf:module/host@0.1.0';",
        "import { hostLog } from './helper.cjs';",
        "import { elapsed } from './later.cjs';",
        "if (typeof log !== 'function' || hostLog !== log || host.log !== log) throw new Error('the three ways to the host log differ');",
        'export const adapter = { elapsed, async handle(_tenant: string, envelope: string): Promise<string> { return envelope; } };',
        '',
      ].join('\n'),
    );
    const builder = join(__dirname, '../component/build.mjs');
    const built = spawnSync(process.execPath, [builder, dir], { encoding: 'utf8' });
    expect(built.stderr).toBe('');
    expect(statSync(join(dir, 'dist/requires-host.wasm')).size).toBeGreaterThan(0);
    const bundled = spawnSync(
      process.execPath,
      ['--input-type=module', '-e', `import { bundleComponent } from ${JSON.stringify(builder)}; process.stdout.write(await bundleComponent({ entry: ${JSON.stringify(join(dir, 'component.ts'))} }));`],
      { encoding: 'utf8' },
    );
    expect(bundled.stderr).toBe('');
    expect(bundled.stdout).not.toContain('Dynamic require');
    expect(bundled.stdout).toMatch(/^import .* from "lf:module\/host@0\.1\.0";$/m);
    expect(bundled.stdout).toMatch(/^import \* as \w+ from "wasi:clocks\/monotonic-clock@0\.3\.0";$/m);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// esbuild writes a comment with each file's path, relative to its working
// directory; that text goes into the component an author publishes.
test("a module's bundle is the same text wherever the build was started, and names no folder of this machine", () => {
  const dir = mkdtempSync(join(tmpdir(), 'lf-bundle-paths-'));
  const elsewhere = mkdtempSync(join(tmpdir(), 'lf-bundle-start-'));
  try {
    writeFileSync(join(dir, 'package.json'), JSON.stringify({ name: 'bundle-paths', lf: { component: 'dist/bundle-paths.wasm' } }));
    writeFileSync(join(dir, 'helper.ts'), "export const greeting = 'hello';\n");
    writeFileSync(
      join(dir, 'component.ts'),
      ["import { greeting } from './helper';", 'export const adapter = { async handle(_tenant: string, envelope: string): Promise<string> { return greeting + envelope; } };', ''].join('\n'),
    );
    const builder = join(__dirname, '../component/build.mjs');
    const script = `import { bundleComponent } from ${JSON.stringify(builder)}; process.stdout.write(await bundleComponent({ entry: ${JSON.stringify(join(dir, 'component.ts'))} }));`;
    const bundleFrom = (cwd: string): string => {
      const run = spawnSync(process.execPath, ['--input-type=module', '-e', script], { cwd, encoding: 'utf8' });
      expect(run.stderr).toBe('');
      return run.stdout;
    };
    const fromHome = bundleFrom(homedir());
    const fromElsewhere = bundleFrom(elsewhere);
    expect(fromHome).toBe(fromElsewhere);
    for (const folder of [dir, realpathSync(dir), elsewhere, homedir()]) expect(fromHome).not.toContain(folder);
    expect(fromHome).toContain('// component.ts');
  } finally {
    rmSync(dir, { recursive: true, force: true });
    rmSync(elsewhere, { recursive: true, force: true });
  }
});

// The release pipeline builds each bundled module from the repository root,
// naming its folder relative to where the build started.
describe('a relative path builds from any starting folder', () => {
  const builder = join(__dirname, '../component/build.mjs');
  const withModule = (run: (parent: string) => void): void => {
    const parent = mkdtempSync(join(tmpdir(), 'lf-relative-'));
    try {
      mkdirSync(join(parent, 'modules/relative'), { recursive: true });
      writeFileSync(join(parent, 'modules/relative/package.json'), JSON.stringify({ name: 'relative', lf: { component: 'dist/relative.wasm' } }));
      writeFileSync(
        join(parent, 'modules/relative/component.ts'),
        'export const adapter = { async handle(_tenant: string, envelope: string): Promise<string> { return envelope; } };\n',
      );
      run(parent);
    } finally {
      rmSync(parent, { recursive: true, force: true });
    }
  };

  test('a relative entry bundles', () => {
    withModule((parent) => {
      const script = `import { bundleComponent } from ${JSON.stringify(builder)}; process.stdout.write(await bundleComponent({ entry: 'modules/relative/component.ts' }));`;
      const run = spawnSync(process.execPath, ['--input-type=module', '-e', script], { cwd: parent, encoding: 'utf8' });
      expect(run.stderr).toBe('');
      expect(run.stdout).toContain('// component.ts');
    });
  });

  test('a relative module folder builds its component', () => {
    withModule((parent) => {
      const script = `import { buildModuleComponent } from ${JSON.stringify(builder)}; const built = await buildModuleComponent('modules/relative'); process.stdout.write(String(built.bytes));`;
      const run = spawnSync(process.execPath, ['--input-type=module', '-e', script], { cwd: parent, encoding: 'utf8' });
      expect(run.stderr).toBe('');
      expect(statSync(join(parent, 'modules/relative/dist/relative.wasm')).size).toBeGreaterThan(0);
    });
  });
});
