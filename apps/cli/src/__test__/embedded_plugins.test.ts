// A plugin module in the embedded host and in the tool: `@lf/pdf` draws a PDF, and the program posts it
// to the shared fake Slack. One program runs through `listen-fire run` and through the embedded host over
// the modules `listen-fire install` wrote, and the fake keeps what each sent. The same program is checked
// by both, and a call the checker refuses is refused with the same words.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { createEmbeddedHost, loadInstalledModules, memoryFileStore, type EmbeddedHost } from 'embed';
import type { ModuleLog } from 'module-kit';

import { installedProject, type InstalledProject } from './installed_project';
import { lf } from './example';
import { botMessages, HEADER, slackWorld, type World } from './slack_world';

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const SLACK_FOLDER = resolve(__dirname, '../../../../modules/slack');
const PDF_FOLDER = resolve(__dirname, '../../../../modules/pdf');

const REPORT = `${HEADER}import { \`@lf/pdf\` as pdf } from plugins

function report(run: <manual-[:Invocations]->>) {
  general = only(chat-[c:Channels WHERE c.Name == "general"]->)
  if (general == null) { fail("no channel general") }
  summary = pdf.render(run.Text ?? "nothing", { name: "summary" })
  write general-[:Messages]-> { Message: "The summary", File: summary }
}

listen to manual-[:Invocations]-> fire report
`;

const WRONG_TYPE = `import { \`@lf/pdf\` as pdf } from plugins

function report(run: <manual-[:Invocations]->>) {
  summary = pdf.render(5)
}

listen to manual-[:Invocations]-> fire report
`;

const WRONG_MEMBER = `import { \`@lf/pdf\` as pdf } from plugins

function report(run: <manual-[:Invocations]->>) {
  summary = pdf.render("text", { name: "summary", extra: 1 })
}

listen to manual-[:Invocations]-> fire report
`;

// The components are built from the modules' sources, as `pnpm build:component` does.
const build = (folder: string) => execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: folder, stdio: 'inherit' });

/** `@lf/<name>@<major.minor>` of the module's package.json, so the test cannot go stale when the version moves. */
function specOf(folder: string, name: string): string {
  const pkg: unknown = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  const version = typeof pkg === 'object' && pkg !== null && 'version' in pkg && typeof pkg.version === 'string' ? pkg.version : undefined;
  const match = version === undefined ? null : /^(\d+\.\d+)\./.exec(version);
  if (match === null) throw new Error(`${name}'s package.json states no version`);
  return `${name}@${match[1]}`;
}

function hostsOf(folder: string): string[] {
  const pkg: unknown = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  const reaches = typeof pkg === 'object' && pkg !== null && 'lf' in pkg && typeof pkg.lf === 'object' && pkg.lf !== null && 'reaches' in pkg.lf ? pkg.lf.reaches : undefined;
  if (!Array.isArray(reaches) || !reaches.every((host) => typeof host === 'string')) throw new Error(`${folder}'s package.json lists no lf.reaches`);
  return reaches;
}

async function project(): Promise<InstalledProject> {
  build(SLACK_FOLDER);
  build(PDF_FOLDER);
  return installedProject({
    modules: [
      { folder: SLACK_FOLDER, spec: specOf(SLACK_FOLDER, '@lf/slack'), hosts: hostsOf(SLACK_FOLDER) },
      { folder: PDF_FOLDER, spec: specOf(PDF_FOLDER, '@lf/pdf'), hosts: hostsOf(PDF_FOLDER) },
    ],
    env: {},
  });
}

/** The embedded host over the installed modules, Slack connected for `acme` to the fake at `url`. */
async function embedded(input: { installed: InstalledProject; url: string; program: string }): Promise<EmbeddedHost> {
  const modules = await loadInstalledModules(input.installed.lfModules, { lendAnyAddress: true });
  const slack = modules.find((each) => each.package === '@lf/slack');
  assert.ok(slack !== undefined && 'module' in slack, 'lf.lock names @lf/slack, an adapter module');
  assert.ok(
    modules.some((each) => each.package === '@lf/pdf' && 'plugin' in each),
    'lf.lock names @lf/pdf, a plugin module',
  );
  const host = createEmbeddedHost({ modules, fileStore: memoryFileStore(), moduleHost: () => ({ log: SILENT, fetch }) });
  await host.connect('acme', { name: 'team_slack', module: slack.module, credential: { accessToken: 'xoxb-test', baseUrl: `${input.url}/slack/` } });
  const saved = await host.save('acme', { name: 'program', source: input.program });
  assert.deepEqual(saved.saved ? [] : saved.problems, []);
  return host;
}

interface Upload {
  bytes: string;
  contentType: string;
  title: string;
}

/** What the fake holds of the uploads that were completed, oldest first (bytes as base64, since a PDF is not text). */
async function uploads(url: string): Promise<Upload[]> {
  const rows: unknown = await (await fetch(`${url}/admin/slack/file/state`)).json();
  assert.ok(Array.isArray(rows), JSON.stringify(rows));
  return rows
    .filter((row: unknown) => typeof row === 'object' && row !== null && Reflect.get(row, 'uploaded') === true)
    .map((row: unknown) => {
      const base64: unknown = typeof row === 'object' && row !== null ? Reflect.get(row, 'content_base64') : undefined;
      const contentType: unknown = typeof row === 'object' && row !== null ? Reflect.get(row, 'content_type') : undefined;
      const title: unknown = typeof row === 'object' && row !== null ? Reflect.get(row, 'title') : undefined;
      return { bytes: typeof base64 === 'string' ? base64 : '', contentType: String(contentType), title: String(title) };
    });
}

async function toolWorld(program: string): Promise<World> {
  const world = await slackWorld(program);
  const connected = lf(world.dir, 'connect', '@lf/pdf', '--yes');
  assert.equal(connected.code, 0, connected.out);
  return world;
}

test('@lf/pdf renders in the embedded host what it renders in listen-fire run', { timeout: 10 * 60_000 }, async () => {
  const installed = await project();
  const world = await toolWorld(REPORT);
  try {
    const ran = lf(world.dir, 'run', 'report', '--text', 'Quarterly update');
    assert.equal(ran.code, 0, ran.out);
    const [fromTool, ...moreTool] = await uploads(world.channels.url);
    assert.deepEqual(moreTool, []);
    assert.ok(fromTool !== undefined, 'the tool uploaded the PDF');
    assert.equal(fromTool.contentType, 'application/pdf');
    assert.equal(Buffer.from(fromTool.bytes, 'base64').subarray(0, 5).toString('latin1'), '%PDF-');

    const host = await embedded({ installed, url: world.channels.url, program: REPORT });
    const [outcome, ...moreRuns] = await host.run('acme', { program: 'program', text: 'Quarterly update' });
    assert.deepEqual(moreRuns, []);
    assert.equal(outcome?.outcome.ok, true, JSON.stringify(outcome?.outcome));

    const [first, second, ...rest] = await uploads(world.channels.url);
    assert.deepEqual(rest, []);
    assert.deepEqual(second, first, 'the embedded host sent the same PDF bytes, content type and name');
    assert.equal(first?.title, 'summary.pdf');
    const posts = (await botMessages(world.channels)).filter((message) => message.text === 'The summary');
    assert.equal(posts.length, 2, 'each run posted its message');
  } finally {
    await world.close();
    await installed.close();
  }
});

test('the embedded host checks a call to @lf/pdf as listen-fire check does', { timeout: 10 * 60_000 }, async () => {
  const installed = await project();
  const world = await toolWorld(WRONG_TYPE);
  try {
    const checked = lf(world.dir, 'check');
    assert.notEqual(checked.code, 0, checked.out);
    const host = await embedded({ installed, url: world.channels.url, program: REPORT });
    const answer = await host.save('acme', { name: 'wrong', source: WRONG_TYPE });
    assert.equal(answer.saved, false);
    const problem = answer.saved ? '' : answer.problems.join('\n');
    const said = (text: string) => /MOV_CALL_ARG_TYPE(?: \(line \d+\))?:? ([^\n]*)/.exec(text)?.[1] ?? assert.fail(`no MOV_CALL_ARG_TYPE in ${text}`);
    assert.equal(said(problem), said(checked.out), 'the same words for the same refusal');
    assert.match(said(problem), /'pdf\.render' expects text for 'text' \(argument 1\), but this argument is number/);
  } finally {
    await world.close();
    await installed.close();
  }
});

test('the embedded host refuses a record with a member the function does not have, in the words listen-fire check uses', { timeout: 10 * 60_000 }, async () => {
  const installed = await project();
  const world = await toolWorld(WRONG_MEMBER);
  try {
    const checked = lf(world.dir, 'check');
    assert.notEqual(checked.code, 0, checked.out);
    const host = await embedded({ installed, url: world.channels.url, program: REPORT });
    const answer = await host.save('acme', { name: 'wrong', source: WRONG_MEMBER });
    assert.equal(answer.saved, false);
    const problem = answer.saved ? '' : answer.problems.join('\n');
    const said = (text: string) => /MOV_CALL_ARG_TYPE(?: \(line \d+\))?:? ([^\n]*extra[^\n]*)/.exec(text)?.[1] ?? assert.fail(`no MOV_CALL_ARG_TYPE naming extra in ${text}`);
    assert.equal(said(problem), said(checked.out), 'the same words for the same refusal');
    assert.match(said(problem), /'pdf\.render' expects .* for 'options' \(argument 2\), which has no key 'extra'/);
  } finally {
    await world.close();
    await installed.close();
  }
});
