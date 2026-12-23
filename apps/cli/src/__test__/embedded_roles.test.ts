// One program in both hosts, its roles filled by installed modules: an extraction asks the models role
// (models=@lf/anthropic before a fake Messages API), `@lf/pdf` draws a letter from what it named, and the
// letter is kept by the files role (files=@lf/s3 before a fake S3). `listen-fire run` runs it in a project
// whose lf.yaml names the two roles; the embedded host runs it over `loadInstalledModules` of the same
// lf-modules, given each role's settings. Both keep the same bytes, send the model the same one request,
// and charge the run the same total. With no models role, both refuse in the tool's words. Installed
// modules that no role names change nothing in either host: each runs the models module named (lf.yaml's
// `core:`, the product's `roles`), and neither sends the letter to an installed files module left unnamed.
// No request reaches a vendor.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingHttpHeaders } from 'node:http';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, test } from 'node:test';
import { z } from 'zod';

import { createEmbeddedHost, loadInstalledModules, memoryEmbeddedHostStore, memoryFileStore } from 'embed';
import type { ModuleLog } from 'module-kit';

import { fakeS3, TEST_ACCESS_KEY_ID, TEST_BUCKET, TEST_REGION, TEST_SECRET_ACCESS_KEY, type FakeS3 } from './fake_s3';
import { installedProject, type InstalledProject } from './installed_project';
import { anthropicModelsModule, filesS3Module, roleModulesProject, type RoleModule, type RoleModuleProject } from './role_module';

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const REPOSITORY = resolve(__dirname, '../../../..');
const PDF_FOLDER = join(REPOSITORY, 'modules/pdf');

/** Not a real key: what a leak would show, wherever it went. */
const KEY = 'sk-ant-test-key-not-real-t8';
const INVOCATION = 'Acme Ltd writes to say hello';

const PROGRAM = `import { \`@lf/pdf\` as pdf } from plugins

node Named: "the company a text names" {
  Name: <text> "the company's name"
}

function welcome(run: <manual-[:Invocations]->>) {
  name = extractOne([run.Text ?? ""], Named)?.Name ?? "nobody"
  letter = pdf.render("Welcome, \${name}", { name: "welcome" })
  return letter
}

listen to manual-[:Invocations]-> fire welcome
`;

/** The tool's words for a role nothing fills, from where the remedy starts (`crates/lf/src/models_role.rs`, `llm_calls.rs`). */
const FILL_MODELS = 'nothing fills the models role';
const REMEDY = 'listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" }';

const opened: Array<{ close(): Promise<void> | void }> = [];
after(async () => {
  await Promise.all(opened.map((o) => o.close()));
});

interface Received {
  headers: IncomingHttpHeaders;
  body: unknown;
}

/** A Messages API that streams the extraction's reply naming Acme Ltd to every request, 300 tokens in and 20 out. */
async function fakeMessagesApi(): Promise<{ url: string; received: Received[] }> {
  const received: Received[] = [];
  const text = JSON.stringify({ record: { Name: { value: 'Acme Ltd', evidence: { item: 0, quote: 'Acme Ltd' } } } });
  const events: Array<[string, object]> = [
    ['message_start', { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 300, output_tokens: 0 } } }],
    ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
    ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text } }],
    ['content_block_stop', { type: 'content_block_stop', index: 0 }],
    ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: 20 } }],
    ['message_stop', { type: 'message_stop' }],
  ];
  const server = createServer((request, response) => {
    let raw = '';
    request.on('data', (chunk: Buffer) => (raw += chunk.toString()));
    request.on('end', () => {
      received.push({ headers: request.headers, body: JSON.parse(raw) });
      response.writeHead(200, { 'content-type': 'text/event-stream' });
      response.end(events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join(''));
    });
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object', 'the fake listens on a port');
  opened.push({ close: () => void server.close() });
  return { url: `http://127.0.0.1:${address.port}`, received };
}

async function s3(): Promise<FakeS3> {
  const made = await fakeS3();
  opened.push(made);
  return made;
}

/** The example project with each role module added from a fake registry, named under lf.yaml's `core:`, connected, and the program written. */
async function toolProject(modules: RoleModule[]): Promise<RoleModuleProject> {
  const made = await roleModulesProject(modules);
  opened.push(made);
  writeFileSync(join(made.dir, 'movements', 'welcome.mvt'), PROGRAM);
  const pdf = await made.run('connect', '@lf/pdf', '--yes');
  assert.equal(pdf.code, 0, pdf.out);
  return made;
}

/** `@lf/pdf` as `listen-fire install` writes it into a project of its own, built from the module's source. */
async function installedPdf(): Promise<InstalledProject> {
  execFileSync(process.execPath, [join(REPOSITORY, 'packages/module-kit/component/build.mjs')], { cwd: PDF_FOLDER, stdio: 'inherit' });
  const pkg = z.object({ version: z.string(), lf: z.object({ reaches: z.array(z.string()) }) }).parse(JSON.parse(readFileSync(join(PDF_FOLDER, 'package.json'), 'utf8')));
  const range = /^(\d+\.\d+)\./.exec(pkg.version)?.[1] ?? assert.fail(`@lf/pdf's version ${pkg.version}`);
  const made = await installedProject({ modules: [{ folder: PDF_FOLDER, spec: `@lf/pdf@${range}`, hosts: pkg.lf.reaches }], env: {} });
  opened.push(made);
  return made;
}

/** What the tool's last run spent, as its run row keeps it. */
function toolSpent(dir: string): number {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'));
  try {
    const rows = z.array(z.object({ spent: z.number() })).parse(db.prepare('select spent_microdollars as spent from run order by rowid desc limit 1').all());
    return rows[0]?.spent ?? assert.fail('the tool kept no run');
  } finally {
    db.close();
  }
}

/** The objects the fake S3 holds, oldest first: the key's shape (tenant, a uuid, the name), the content type and the bytes as base64. */
function kept(store: FakeS3): Array<{ key: string; contentType: string | undefined; bytes: string }> {
  return [...store.objects.entries()].map(([key, object]) => ({ key: key.replace(/^[^/]+\/[0-9a-f-]{36}\//, '<tenant>/<uuid>/'), contentType: object.contentType, bytes: object.body.toString('base64') }));
}

const filesSettings = { bucket: TEST_BUCKET, region: TEST_REGION, access_key_id: TEST_ACCESS_KEY_ID, secret_access_key: TEST_SECRET_ACCESS_KEY };

test('an extraction, a plugin and a kept file give the same bytes and the same cost in both hosts', { timeout: 10 * 60_000 }, async () => {
  const fake = await fakeMessagesApi();
  const toolS3 = await s3();
  const project = await toolProject([anthropicModelsModule({ apiKey: KEY, baseUrl: fake.url }), filesS3Module({ baseUrl: toolS3.url })]);
  assert.ok(existsSync(join(project.dir, 'lf-modules')), 'add wrote lf-modules');

  const ran = await project.run('run', 'welcome', '--text', INVOCATION);
  assert.equal(ran.code, 0, ran.out);
  const fromTool = kept(toolS3);
  assert.equal(fromTool.length, 1, `the tool kept one file: ${JSON.stringify(fromTool.map((o) => o.key))}\n${ran.out}`);
  assert.equal(fromTool[0]?.key, '<tenant>/<uuid>/welcome.pdf');
  assert.equal(Buffer.from(fromTool[0]?.bytes ?? '', 'base64').subarray(0, 5).toString('latin1'), '%PDF-');
  const toolCost = toolSpent(project.dir);
  assert.ok(toolCost > 0, `the tool charged the call: ${toolCost}`);
  assert.equal(fake.received.length, 1, ran.out);

  const nodeS3 = await s3();
  const pdf = await installedPdf();
  const modules = [
    ...(await loadInstalledModules(join(project.dir, 'lf-modules'), {
      roles: {
        models: { module: '@lf/anthropic', settings: { api_key: KEY }, baseUrlOverride: fake.url },
        files: { module: '@lf/s3', settings: filesSettings, baseUrlOverride: nodeS3.url },
      },
    })),
    ...(await loadInstalledModules(pdf.lfModules)),
  ];
  const store = memoryEmbeddedHostStore();
  const host = createEmbeddedHost({ modules, store, moduleHost: () => ({ log: SILENT }) });
  const saved = await host.save('local', { name: 'welcome', source: PROGRAM });
  assert.deepEqual(saved, { saved: true, listens: 1 });
  const [outcome, ...more] = await host.run('local', { program: 'welcome', text: INVOCATION });
  assert.deepEqual(more, []);
  assert.equal(outcome?.outcome.ok, true, JSON.stringify(outcome?.outcome));

  assert.deepEqual(kept(nodeS3), fromTool, 'the embedded host kept the same letter, under a key of the same shape, through the files role');
  assert.equal(fake.received.length, 2, 'each host sent the model one request');
  assert.deepEqual(fake.received[1]?.body, fake.received[0]?.body, 'the same request');
  for (const { headers, body } of fake.received) {
    assert.equal(headers['x-api-key'], KEY);
    assert.ok(!JSON.stringify(body).includes(KEY), 'the key is in no request body');
  }
  const nodeCost = outcome?.outcome.ok === true ? outcome.outcome.spentMicrodollars : undefined;
  assert.equal(nodeCost, toolCost, 'the same total');
  assert.equal((await store.runs.get(outcome?.runId ?? ''))?.spentMicrodollars, toolCost);
});

test('with no models role, both hosts refuse the extraction in the tool\'s words', { timeout: 10 * 60_000 }, async () => {
  const toolS3 = await s3();
  const project = await toolProject([filesS3Module({ baseUrl: toolS3.url })]);
  const ran = await project.run('run', 'welcome', '--text', INVOCATION);
  assert.notEqual(ran.code, 0, ran.out);
  assert.ok(ran.out.includes(FILL_MODELS) && ran.out.includes(REMEDY) && ran.out.includes('(MODELS_ROLE_EMPTY)'), ran.out);

  const pdf = await installedPdf();
  const nodeS3 = await s3();
  const modules = [
    ...(await loadInstalledModules(join(project.dir, 'lf-modules'), { roles: { files: { module: '@lf/s3', settings: filesSettings, baseUrlOverride: nodeS3.url } } })),
    ...(await loadInstalledModules(pdf.lfModules)),
  ];
  const host = createEmbeddedHost({ modules, moduleHost: () => ({ log: SILENT }) });
  assert.deepEqual(await host.save('local', { name: 'welcome', source: PROGRAM }), { saved: true, listens: 1 });
  const [outcome] = await host.run('local', { program: 'welcome', text: INVOCATION });
  const error = outcome?.outcome.ok === false ? outcome.outcome.error : JSON.stringify(outcome?.outcome);
  assert.ok(error.includes(FILL_MODELS) && error.includes(REMEDY) && error.includes('(MODELS_ROLE_EMPTY)'), error);
  assert.deepEqual(kept(nodeS3), [], 'nothing was kept');
});

test('installed modules that no role names change nothing in either host: each runs the models module named, and keeps the letter off the unnamed files module', { timeout: 10 * 60_000 }, async () => {
  const fake = await fakeMessagesApi();
  const toolS3 = await s3();
  const anthropic = anthropicModelsModule({ apiKey: KEY, baseUrl: fake.url });
  const openai = openaiModelsModule();
  const files = filesS3Module({ baseUrl: toolS3.url });
  const made = await roleModulesProject([anthropic, openai, files], { added: false });
  opened.push(made);
  for (const { written } of [anthropic, openai, files]) {
    const added = await made.run('add', written, '--yes');
    assert.equal(added.code, 0, added.out);
  }
  // lf.yaml names the models module only: the files role stays at its default, the project's own folder.
  appendFileSync(join(made.dir, 'lf.yaml'), '\ncore:\n  models: "@lf/anthropic"\n');
  for (const { written, settings } of [anthropic, files]) {
    const given = Object.entries(settings ?? {}).flatMap(([setting, value]) => ['--setting', `${setting}=${value}`]);
    const connected = await made.run('connect', written, '--yes', ...given);
    assert.equal(connected.code, 0, connected.out);
  }
  const pdfConnected = await made.run('connect', '@lf/pdf', '--yes');
  assert.equal(pdfConnected.code, 0, pdfConnected.out);
  writeFileSync(join(made.dir, 'movements', 'welcome.mvt'), PROGRAM);
  const ran = await made.run('run', 'welcome', '--text', INVOCATION);
  assert.equal(ran.code, 0, ran.out);
  assert.equal(fake.received.length, 1, 'the tool asked the models module lf.yaml names');
  assert.deepEqual(kept(toolS3), [], 'the tool kept nothing through the unnamed files module');
  const toolCost = toolSpent(made.dir);

  const pdf = await installedPdf();
  const modules = [
    ...(await loadInstalledModules(join(made.dir, 'lf-modules'), { roles: { models: { module: '@lf/anthropic', settings: { api_key: KEY }, baseUrlOverride: fake.url } } })),
    ...(await loadInstalledModules(pdf.lfModules)),
  ];
  assert.deepEqual(
    modules.map((each) => ('role' in each ? each.package : 'other')),
    ['models=@lf/anthropic', 'other'],
    'the embedded host loaded the models module named, and no installed module no role names',
  );
  const host = createEmbeddedHost({ modules, fileStore: memoryFileStore(), moduleHost: () => ({ log: SILENT }) });
  assert.deepEqual(await host.save('local', { name: 'welcome', source: PROGRAM }), { saved: true, listens: 1 });
  const [outcome] = await host.run('local', { program: 'welcome', text: INVOCATION });
  assert.equal(outcome?.outcome.ok, true, JSON.stringify(outcome?.outcome));
  assert.equal(fake.received.length, 2, 'the embedded host asked the models module named');
  assert.deepEqual(fake.received[1]?.body, fake.received[0]?.body, 'the same request');
  assert.deepEqual(kept(toolS3), [], 'the embedded host kept nothing through the unnamed files module');
  assert.equal(outcome?.outcome.ok === true ? outcome.outcome.spentMicrodollars : undefined, toolCost, 'the same total');
});

/** models=@lf/openai (role-modules/models-openai, built before the tests), added and not connected. */
function openaiModelsModule(): RoleModule {
  const folder = join(REPOSITORY, 'role-modules/models-openai');
  const { lf: declared } = z.object({ lf: z.object({ name: z.string(), role: z.string(), component: z.string(), reaches: z.array(z.string()) }) }).parse(JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8')));
  const wasm = join(folder, declared.component);
  assert.ok(existsSync(wasm), `${wasm} is not built: run corepack pnpm build:component in role-modules/models-openai`);
  return { wasm, written: `${declared.role}=${declared.name}`, manifest: { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, role: declared.role, capabilities: [] }, listed: declared.reaches };
}
