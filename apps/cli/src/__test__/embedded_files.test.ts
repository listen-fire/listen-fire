// A module that moves files, in the embedded host and in the tool: `@lf/slack` uploads a file through
// the three upload calls of the shared fake Slack (packages/fake-channels). The embedded host is given
// the store the file is kept in (`fileStore`); the module is the one `listen-fire install` wrote, loaded
// from the project's lf-modules. One program runs through `listen-fire run` and through the embedded host,
// and the fake keeps what each sent. A file Slack owns is the other half: the tool stores it in the run
// before a write, the embedded host does not, and the write fails naming the file.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { createEmbeddedHost, loadInstalledModules, memoryFileStore, type ModuleFileStore } from 'embed';
import type { ModuleLog } from 'module-kit';

import { fakeChannels } from './gmail_fixture';
import { installedProject, type InstalledProject } from './installed_project';
import { lf } from './example';
import { botMessages, HEADER, seedSlack, slackWorld } from './slack_world';

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const SLACK_FOLDER = resolve(__dirname, '../../../../modules/slack');

const POST = `${HEADER}
function post(run: <manual-[:Invocations]->>) {
  general = only(chat-[c:Channels WHERE c.Name == "general"]->)
  if (general == null) { fail("no channel general") }
  write general-[:Messages]-> { Message: "The note", File: File.from(run.Text ?? "nothing", "text") }
}

listen to manual-[:Invocations]-> fire post
`;

const COPY = `${HEADER}
function copy_file(run: <manual-[:Invocations]->>) {
  general = only(chat-[c:Channels WHERE c.Name == "general"]->)
  if (general == null) { fail("no channel general") }
  source = only(general-[m:Messages WHERE m.Message == "Small file here"]->)
  if (source == null) { fail("no message with the file") }
  attached = only(source-[:Files]->)
  if (attached == null) { fail("no attachment") }
  write general-[:Messages]-> { Message: "The file back", File: attached.File }
}

listen to manual-[:Invocations]-> fire copy_file
`;

// The component is built from the module's sources, as `pnpm build:component` does.
const build = () => execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: SLACK_FOLDER, stdio: 'inherit' });

/** `@lf/slack@<major.minor>` of the module's package.json, so the test cannot go stale when the version moves. */
function slackSpec(): string {
  const pkg: unknown = JSON.parse(readFileSync(join(SLACK_FOLDER, 'package.json'), 'utf8'));
  const version = typeof pkg === 'object' && pkg !== null && 'version' in pkg && typeof pkg.version === 'string' ? pkg.version : undefined;
  const match = version === undefined ? null : /^(\d+\.\d+)\./.exec(version);
  if (match === null) throw new Error("Slack's package.json states no version");
  return `@lf/slack@${match[1]}`;
}

function slackHosts(): string[] {
  const pkg: unknown = JSON.parse(readFileSync(join(SLACK_FOLDER, 'package.json'), 'utf8'));
  const reaches = typeof pkg === 'object' && pkg !== null && 'lf' in pkg && typeof pkg.lf === 'object' && pkg.lf !== null && 'reaches' in pkg.lf ? pkg.lf.reaches : undefined;
  if (!Array.isArray(reaches) || !reaches.every((host) => typeof host === 'string')) throw new Error("Slack's package.json lists no lf.reaches");
  return reaches;
}

async function slackProject(): Promise<InstalledProject> {
  build();
  return installedProject({ modules: [{ folder: SLACK_FOLDER, spec: slackSpec(), hosts: slackHosts() }], env: {} });
}

interface Upload {
  bytes: string;
  contentType: string;
  title: string;
}

/** What the fake holds of the uploads that were completed, oldest first. */
async function uploads(url: string): Promise<Upload[]> {
  const rows: unknown = await (await fetch(`${url}/admin/slack/file/state`)).json();
  assert.ok(Array.isArray(rows), JSON.stringify(rows));
  return rows
    .filter((row: unknown) => typeof row === 'object' && row !== null && Reflect.get(row, 'uploaded') === true)
    .map((row: unknown) => {
      const base64: unknown = typeof row === 'object' && row !== null ? Reflect.get(row, 'content_base64') : undefined;
      const contentType: unknown = typeof row === 'object' && row !== null ? Reflect.get(row, 'content_type') : undefined;
      const title: unknown = typeof row === 'object' && row !== null ? Reflect.get(row, 'title') : undefined;
      return { bytes: Buffer.from(typeof base64 === 'string' ? base64 : '', 'base64').toString('utf8'), contentType: String(contentType), title: String(title) };
    });
}

/** The embedded host over the installed Slack, connected for `acme` to the fake at `url`. Its `render` keeps the text through the same store, under the name the tool gives a file the program made from text. */
async function embeddedSlack(input: { project: InstalledProject; url: string; program: string; fileStore: ModuleFileStore; log?: ModuleLog }) {
  const modules = await loadInstalledModules(input.project.lfModules, { lendAnyAddress: true });
  const slack = modules.find((each) => each.package === '@lf/slack');
  assert.ok(slack !== undefined && 'module' in slack, 'lf.lock names @lf/slack, an adapter module');
  const host = createEmbeddedHost({
    modules,
    fileStore: input.fileStore,
    moduleHost: () => ({ log: input.log ?? SILENT, fetch }),
    engine: {
      files: {
        render: async ({ content }) => {
          const bytes = new TextEncoder().encode(content);
          return input.fileStore.store({ tenant: 'acme', name: 'movement-artifact.txt', contentType: 'text/plain', size: bytes.length, body: (async function* () { yield bytes; })() });
        },
      },
    },
  });
  await host.connect('acme', { name: 'team_slack', module: slack.module, credential: { accessToken: 'xoxb-test', baseUrl: `${input.url}/slack/` } });
  const saved = await host.save('acme', { name: 'program', source: input.program });
  assert.deepEqual(saved.saved ? [] : saved.problems, []);
  return host;
}

test('a Slack upload through the embedded host sends what listen-fire run sends', { timeout: 10 * 60_000 }, async () => {
  const project = await slackProject();
  const world = await slackWorld(POST);
  try {
    const ran = lf(world.dir, 'run', 'post', '--text', 'hello file');
    assert.equal(ran.code, 0, ran.out);
    const [fromTool, ...moreTool] = await uploads(world.channels.url);
    assert.deepEqual(moreTool, []);
    assert.ok(fromTool !== undefined, 'the tool uploaded a file');
    assert.equal(fromTool.bytes, 'hello file');

    const host = await embeddedSlack({ project, url: world.channels.url, program: POST, fileStore: memoryFileStore() });
    const [outcome, ...moreRuns] = await host.run('acme', { program: 'program', text: 'hello file' });
    assert.deepEqual(moreRuns, []);
    assert.equal(outcome?.outcome.ok, true, JSON.stringify(outcome?.outcome));

    const [first, second, ...rest] = await uploads(world.channels.url);
    assert.deepEqual(rest, []);
    assert.deepEqual(second, first, 'the embedded host sent the same bytes, content type and name');
    assert.equal(first?.title, fromTool.title);
    const notes = (await botMessages(world.channels)).filter((message) => message.text === 'The note');
    assert.equal(notes.length, 2, 'each run posted its message');
  } finally {
    await world.close();
    await project.close();
  }
});

test('a file a vendor owns is refused by the kit before the store is asked, by name', { timeout: 10 * 60_000 }, async () => {
  const project = await slackProject();
  const channels = await fakeChannels();
  try {
    await seedSlack(channels, [
      { entity_type: 'file', id: 'FTXT', data: { name: 'hello.txt', mimetype: 'text/plain', content: 'Hello Slack' } },
      { entity_type: 'message', id: '1750009100.000100', data: { channel: 'C001', ts: '1750009100.000100', user: 'U001', text: 'Small file here', files: [{ id: 'FTXT', name: 'hello.txt', mimetype: 'text/plain', size: 11, url_private: 'http://files.invalid/FTXT' }] } },
    ]);
    const asked: string[] = [];
    const memory = memoryFileStore();
    const fileStore: ModuleFileStore = {
      store: (input) => (asked.push('store'), memory.store(input)),
      read: (input) => (asked.push('read'), memory.read(input)),
      remove: (input) => (asked.push('remove'), memory.remove(input)),
    };
    const logged: string[] = [];
    const keep = (line: string) => void logged.push(line);
    const host = await embeddedSlack({ project, url: channels.url, program: COPY, fileStore, log: { debug: keep, info: keep, warn: keep, error: keep } });
    // The module's own retry lines are written to the process's output, not to the host's log.
    const written: string[] = [];
    const [stdout, stderr] = [process.stdout.write, process.stderr.write];
    const tap = (write: typeof process.stdout.write): typeof process.stdout.write =>
      function (this: unknown, chunk: unknown, ...rest: unknown[]) {
        written.push(String(chunk));
        return Reflect.apply(write, this, [chunk, ...rest]);
      } as typeof process.stdout.write;
    process.stdout.write = tap(stdout);
    process.stderr.write = tap(stderr);
    const started = Date.now();
    let outcomes;
    try {
      outcomes = await host.run('acme', { program: 'program' });
    } finally {
      process.stdout.write = stdout;
      process.stderr.write = stderr;
    }
    const [outcome] = outcomes;
    const tookMs = Date.now() - started;
    assert.equal(outcome?.outcome.ok, false, JSON.stringify(outcome?.outcome));
    // A refusal no second try changes: the module's retry would log each new try.
    assert.deepEqual([...logged, ...written].filter((line) => line.includes('asking again')), [], `the module asked again (the run took ${tookMs} ms)`);
    const said = JSON.stringify(outcome?.outcome);
    assert.match(said, /this file is held by \\"slack\\", not by this host's file store, so a call cannot read it here/, said);
    assert.match(said, /hello\.txt/, said);
    assert.deepEqual(asked, [], 'the store was not asked');
    assert.deepEqual(await uploads(channels.url), [], 'the fake received no upload');
  } finally {
    await channels.stop();
    await project.close();
  }
});
