// E17: a judge module whose code computes for ever, in `listen-fire serve`. A webhook's run waits on the
// judgment; its sender gives up after 3 s. The server goes on answering, a second webhook's run starts,
// and the first run keeps its lease while listen-fire still waits for the judge (615 s, far beyond this
// test). The judgment's own deadline, and what a retired or overrun copy does, are proved with short
// deadlines in crates/module-component (tests/role.rs, tests/hello.rs) and crates/lf (kept_module.rs).

import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHmac } from 'node:crypto';
import { appendFileSync, copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, test } from 'node:test';
import { stringify } from 'yaml';
import { z } from 'zod';

import { externalPort, lfCommand, project, served, type Served } from './example';
import { lf, ok } from './interactive';
import { roleModulesProject, type RoleModule, type RoleModuleProject } from './role_module';

const REPOSITORY = resolve(__dirname, '../../../..');
process.env.LF_SERVE_MODULE ??= join(REPOSITORY, 'apps/cli/node_modules/.bin/serve-module');
const MODULE_KIT = join(REPOSITORY, 'packages/module-kit');

const opened: RoleModuleProject[] = [];
after(async () => {
  await Promise.all(opened.map((o) => o.close()));
});

/** The kit's fixture judge (packages/module-kit/__test__/fixtures/models-echo, `node build.mjs asking`),
 *  whose mode `spin` computes without end; and the models module it is lent, never asked. */
function spinningJudge(): RoleModule[] {
  const wasm = join(MODULE_KIT, '__test__/fixtures/models-echo/asker.wasm');
  assert.ok(existsSync(wasm), `${wasm} is not built: run node packages/module-kit/__test__/fixtures/models-echo/build.mjs asking`);
  const judge = { wasm, written: 'judge=@acme/asker', manifest: { name: '@acme/asker', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'judge', capabilities: ['models'] }, settings: { mode: 'spin' } };
  const at = join(REPOSITORY, 'role-modules/models-anthropic');
  const { lf: declared } = z.object({ lf: z.object({ name: z.string(), role: z.string(), component: z.string(), reaches: z.array(z.string()).default([]) }) }).parse(JSON.parse(readFileSync(join(at, 'package.json'), 'utf8')));
  const models = {
    wasm: join(at, declared.component),
    written: `${declared.role}=${declared.name}`,
    manifest: { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, role: declared.role, capabilities: [] },
    settings: { api_key: 'sk-ant-test-key-not-real-e17', base_url_override: 'http://127.0.0.1:9' },
    listed: declared.reaches,
  };
  return [models, judge];
}

/** On a company event, writes a company whose name the companies module finds twice, so the write is judged. */
const ADDING = `import { acme_crm, companies } from adapters
import { acme } from credentials

crm = connect acme_crm using acme
co = connect companies

function add(company: <crm-[:Company]->>) {
  written = write co-[:Companies]-> { Name: "Acme", Domain: "acme.example" }
  return written.Name
}

listen to crm-[:Company]-> fire add
`;

async function judgedProject(): Promise<RoleModuleProject> {
  const made = await roleModulesProject(spinningJudge());
  opened.push(made);
  const { dir } = made;
  rmSync(join(dir, 'movements'), { recursive: true });
  mkdirSync(join(dir, 'movements'));
  const companies = join(dir, 'externals/companies');
  mkdirSync(companies, { recursive: true });
  copyFileSync(resolve(__dirname, 'judge_module/companies.ts'), join(companies, 'companies.ts'));
  writeFileSync(
    join(companies, 'lf-external.yaml'),
    stringify({
      name: 'companies',
      kind: 'adapter',
      module: './companies.ts',
      env: { LF_TEST_MODULE_KIT: MODULE_KIT, LF_TEST_COMPANIES_STATE: join(dir, 'companies-state.json'), LF_TEST_COMPANIES_CALLS: join(dir, 'companies-calls.log') },
    }),
  );
  writeFileSync(join(dir, 'movements/add.mvt'), ADDING);
  return made;
}

const Run = z.object({ id: z.string(), status: z.string(), started_at: z.string(), lease_until: z.string().nullable(), outcome: z.string().nullable() });

function runsOf(dir: string): Array<z.infer<typeof Run>> {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'), { readOnly: true });
  try {
    return z.array(Run).parse(db.prepare('select id, status, started_at, lease_until, outcome from run order by started_at').all());
  } finally {
    db.close();
  }
}

const pause = (ms: number) => new Promise((waited) => setTimeout(waited, ms));

/** A signed company event at the `/hooks` door; its sender gives up after `limitMs`. */
function deliver(port: number, id: string, limitMs: number): Promise<string> {
  const body = JSON.stringify({ companies: [{ id, Name: `Company ${id}` }] });
  const signature = createHmac('sha256', 'dev-acme-webhook-secret').update(body).digest('hex');
  return fetch(`http://127.0.0.1:${port}/hooks/acme_crm/acme`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-listen-fire-signature': signature },
    body,
    signal: AbortSignal.timeout(limitMs),
  }).then(
    (answer) => `answered ${answer.status}`,
    (error: unknown) => `gave up (${error instanceof Error ? error.name : String(error)})`,
  );
}

test('a judge that never returns holds no webhook, and the run waiting on it keeps its lease after its sender gives up', async () => {
  const at = await judgedProject();
  // Its runs wait on the judge for ten minutes, so the stop waits for them one second, not 25.
  const serving = await served(at.dir, [], { ...at.env, LF_SERVE_STOP_WAIT_MS: '1000' });
  let stopped = false;
  try {
    const sent = Date.now();
    assert.equal(await deliver(serving.port, 'c-100', 3_000), 'gave up (TimeoutError)', 'the first run waits on the judge');
    const [first] = runsOf(at.dir);
    assert.ok(first !== undefined, 'the first run started');

    // R1: the server answers, and a second webhook's run starts, while the judge's code computes.
    const asked = Date.now();
    const answer = await fetch(`http://127.0.0.1:${serving.port}/files/no-such-file`, { signal: AbortSignal.timeout(5_000) });
    const answeredAfter = Date.now() - asked;
    console.log(`a GET while the judge computes: ${answer.status} after ${answeredAfter} ms`);
    assert.equal(answer.status, 404);
    assert.ok(answeredAfter < 2_000, `answered after ${answeredAfter} ms`);
    const second = deliver(serving.port, 'c-101', 2_000);
    const posted = Date.now();
    await second;
    const runs = runsOf(at.dir);
    console.log(`runs 2 s after the second webhook: ${JSON.stringify(runs.map(({ status }) => status))}`);
    assert.equal(runs.length, 2, `the second webhook's run started within ${Date.now() - posted} ms`);

    // R2: past the first lease's end, the first run is still running, its lease renewed.
    await pause(Math.max(0, sent + 70_000 - Date.now()));
    const later = runsOf(at.dir).find(({ id }) => id === first.id);
    console.log(`the first run 70 s after its webhook: ${JSON.stringify(later)}`);
    assert.equal(later?.status, 'running', later?.outcome ?? '');
    assert.ok(later.lease_until !== null && Date.parse(later.lease_until) > Date.now(), `its lease ends ${later.lease_until}`);

    await stoppedWithItsExternal(serving, at.dir);
    stopped = true;
  } finally {
    if (!stopped) await serving.kill();
  }
});

/** Stops `serve` with SIGTERM, which must exit by itself within 15 s, and then the example's external it
 *  started answers no more. (A SIGKILL leaves listen-fire no turn to stop it, and the orphan holds the
 *  test's pipes open, so the file never ends.) */
async function stoppedWithItsExternal(serving: Served, dir: string): Promise<number> {
  const port = externalPort(dir);
  const asked = Date.now();
  const exited = await Promise.race([serving.stop().then(() => true), pause(15_000).then(() => false)]);
  const stoppedAfter = Date.now() - asked;
  assert.ok(exited, `serve had not exited 15 s after SIGTERM:\n${serving.lines.join('\n')}`);
  const answered = await fetch(`http://127.0.0.1:${port}/`, { signal: AbortSignal.timeout(2_000) }).then(
    () => 'answered',
    (error: unknown) => `no answer (${String(error instanceof Error ? (error.cause ?? error) : error)})`,
  );
  assert.match(answered, /ECONNREFUSED/, `the external on port ${port} after serve exited: ${answered}`);
  return stoppedAfter;
}

/** A signed company event at the example's `/hooks` door, its company named `name`: the status it was answered. */
function deliverCompany(port: number, id: string, name: string): Promise<number> {
  const body = JSON.stringify({ companies: [{ id, Name: name }] });
  const signature = createHmac('sha256', 'dev-acme-webhook-secret').update(body).digest('hex');
  return fetch(`http://127.0.0.1:${port}/hooks/acme_crm/acme`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-listen-fire-signature': signature },
    body,
    signal: AbortSignal.timeout(30_000),
  }).then(async (answer) => {
    await answer.text();
    return answer.status;
  });
}

const Listed = z.object({ runs: z.array(z.object({ runId: z.string(), status: z.string() })) });

/** The example project with a listen on its companies that writes each company's name to the kit's keeper
 *  fixture (a component), whose `slow:<ms>` write takes that long and logs `keeper slow write=` once made. */
async function keeperProject(lfYaml: string): Promise<{ dir: string; env: Record<string, string>; inProject: (...args: string[]) => string }> {
  const dir = project();
  const modules = join(dir, 'lf-modules');
  mkdirSync(join(modules, 'keeper'), { recursive: true });
  const keeper = execFileSync(process.execPath, [join(MODULE_KIT, '__test__/fixtures/keeper/build.mjs')], { encoding: 'utf8' }).trim();
  copyFileSync(keeper, join(modules, 'keeper', 'keeper.wasm'));
  writeFileSync(join(modules, 'keeper', 'package.json'), JSON.stringify({ name: '@lf/keeper', version: '0.0.0', lf: { component: 'keeper.wasm', reaches: [], capabilities: ['state'] } }));
  mkdirSync(join(dir, 'externals', 'keeper'), { recursive: true });
  writeFileSync(join(dir, 'externals', 'keeper', 'lf-external.yaml'), 'name: keeper\ncomponent: "@lf/keeper"\n');
  appendFileSync(join(dir, 'lf.yaml'), lfYaml);
  const env = { LF_MODULES_DIR: modules };
  await ok(lf(dir, ['credential', 'add', '--module', 'keeper', 'k1'], { answers: ['secret-token'], env }));
  rmSync(join(dir, 'movements', 'companies.mvt'));
  writeFileSync(
    join(dir, 'movements', 'noted.mvt'),
    `import { acme_crm, \`@lf/keeper\` as keeper } from adapters
import { acme, k1 } from credentials

crm = connect acme_crm using acme
far = connect keeper using k1

function noted(company: <crm-[:Company]->>) {
  write far-[:Notes]-> { Text: company.Name }
  return 1
}

listen to crm-[:Company]-> fire noted
`,
  );
  const inProject = (...args: string[]) => {
    const run = spawnSync(...lfCommand(args), { cwd: dir, env: { ...process.env, ...env, NODE_NO_WARNINGS: '1' }, encoding: 'utf8' });
    return `${run.stdout}${run.stderr}`;
  };
  return { dir, env, inProject };
}

// E18: two webhooks' runs in one `serve` each write through the kit's keeper fixture (a component), on the
// one copy of it the server's thread keeps. Run 1's write runs past the 3 s limit while run 2's write is in
// flight on that copy: run 2 starts 2 s in and its write ends 4 s in, a second past run 1's limit and a
// second within its own. Run 1 fails as timed out; run 2's write is left to end, is made once, and its run
// completes. (E17 stopped the copy at run 1's limit, and run 2's write failed with it.)
test('a call past its time limit leaves another run\'s write in flight on the same copy to end, made once', async () => {
  const { dir, env, inProject } = await keeperProject('callTimeout: 3\n');
  const serving = await served(dir, [], env);
  try {
    const first = deliverCompany(serving.port, 'c-1', 'late:8000');
    await pause(2_000);
    const second = deliverCompany(serving.port, 'c-2', 'slow:2000');
    assert.deepEqual(await Promise.all([first, second]), [202, 202]);
    const { runs } = Listed.parse(JSON.parse(inProject('runs', '--json')));
    console.log(`the two runs: ${JSON.stringify(runs.map(({ status }) => status))}`);
    assert.deepEqual(runs.map(({ status }) => status).sort(), ['completed', 'failed']);
    const failed = runs.find(({ status }) => status === 'failed');
    const shown = inProject('runs', 'show', failed?.runId ?? '', '--json');
    assert.match(shown, /did not answer \\"createRecord\\" within 3s/);
    assert.equal(serving.lines.filter((line) => line.includes('keeper slow write=')).length, 1, serving.lines.join('\n'));

    // E21: the write that timed out may have been applied, so it is marked, and a rerun asks for --force.
    assert.match(shown, /"writeFailed":\s*"mayHaveApplied"/, shown);
    const refused = inProject('runs', 'rerun', failed?.runId ?? '');
    console.log(`runs rerun: ${refused}`);
    assert.match(refused, /failed on a write that may have been applied, which a rerun from the start may make again/);
    assert.match(refused, /--force/);
    const forced = inProject('runs', 'rerun', failed?.runId ?? '', '--force');
    console.log(`runs rerun --force: ${forced}`);
    assert.match(forced, /attempt 2/);
  } finally {
    await serving.stop();
    rmSync(dir, { recursive: true, force: true });
  }
});

/** Until `count` runs are running in the project's store, for at most ten seconds: their ids. */
async function runningRuns(dir: string, count: number): Promise<string[]> {
  const until = Date.now() + 10_000;
  for (;;) {
    const running = runsOf(dir).filter(({ status }) => status === 'running');
    if (running.length >= count || Date.now() > until) return running.map(({ id }) => id);
    await pause(100);
  }
}

// E21: a stop (SIGTERM) waits for the runs that `/hooks` deliveries started: three writes of 3 s each, in
// flight when the stop comes, are each made, every sender is answered 202, and the server exits after they
// end, well within the 25 s it waits at most.
test('a stop waits for the webhook runs in flight, and each of their writes is made', async () => {
  const { dir, env } = await keeperProject('');
  const serving = await served(dir, [], env);
  try {
    const senders = ['c-1', 'c-2', 'c-3'].map((id) => deliverCompany(serving.port, id, `slow:3000:${id}`));
    assert.equal((await runningRuns(dir, 3)).length, 3, 'the three runs started');
    const stoppedAfter = await stoppedWithItsExternal(serving, dir);
    console.log(`serve exited ${stoppedAfter} ms after SIGTERM`);
    assert.deepEqual(await Promise.all(senders), [202, 202, 202]);
    assert.equal(serving.lines.filter((line) => line.includes('keeper slow write=')).length, 3, serving.lines.join('\n'));
    assert.deepEqual(runsOf(dir).map(({ status }) => status), ['completed', 'completed', 'completed']);
    assert.ok(stoppedAfter < 15_000, `exited ${stoppedAfter} ms after the stop`);
    assert.ok(!serving.lines.some((line) => line.includes('cut off by the stop')), serving.lines.join('\n'));
  } finally {
    await serving.kill();
    rmSync(dir, { recursive: true, force: true });
  }
});

// E21: a run longer than the stop's wait (a second of budget here, of which the runs get 0.8 s) is cut off: the server exits at the wait's end
// and names the run.
test('a stop exits at its wait with one line for each webhook run still in flight', async () => {
  const { dir, env } = await keeperProject('');
  const serving = await served(dir, [], { ...env, LF_SERVE_STOP_WAIT_MS: '1000' });
  try {
    const sender = deliverCompany(serving.port, 'c-1', 'slow:20000').then(String, (error: unknown) => `no answer (${String(error)})`);
    const [run] = await runningRuns(dir, 1);
    assert.ok(run !== undefined, 'the run started');
    const stoppedAfter = await stoppedWithItsExternal(serving, dir);
    console.log(`serve exited ${stoppedAfter} ms after SIGTERM; the sender: ${await sender}`);
    assert.ok(stoppedAfter >= 800 && stoppedAfter < 6_000, `exited ${stoppedAfter} ms after the stop`);
    assert.deepEqual(
      serving.lines.filter((line) => line.includes('cut off by the stop')),
      [`run ${run} was cut off by the stop: it had not ended 0.8s after listen-fire was asked to stop`],
    );
    assert.notEqual(await sender, '202');
  } finally {
    await serving.kill();
    rmSync(dir, { recursive: true, force: true });
  }
});

// E22: a second signal during the wait ends it at once: the run still running is named, and the external is
// stopped. The wait would be 20 s (the default 25 s budget less 5 s), and the run needs 40 s.
test('a second stop signal ends the wait for the webhook runs at once', async () => {
  const { dir, env } = await keeperProject('');
  const serving = await served(dir, [], env);
  try {
    const sender = deliverCompany(serving.port, 'c-1', 'slow:40000').then(String, (error: unknown) => `no answer (${String(error)})`);
    const [run] = await runningRuns(dir, 1);
    assert.ok(run !== undefined, 'the run started');
    serving.signal('SIGTERM');
    await pause(1_500);
    assert.ok(!serving.lines.some((line) => line.includes('cut off by the stop')), 'the first signal waits');
    const second = Date.now();
    serving.signal('SIGINT');
    const exited = await Promise.race([serving.exited.then(() => true), pause(10_000).then(() => false)]);
    const secondToExit = Date.now() - second;
    console.log(`serve exited ${secondToExit} ms after the second signal; the sender: ${await sender}`);
    assert.ok(exited, `serve had not exited 10 s after the second signal:\n${serving.lines.join('\n')}`);
    assert.ok(secondToExit < 5_000, `exited ${secondToExit} ms after the second signal`);
    assert.equal(serving.lines.filter((line) => line.includes('cut off by the stop')).length, 1, serving.lines.join('\n'));
    assert.match(serving.lines.find((line) => line.includes('cut off by the stop')) ?? '', new RegExp(`^run ${run} was cut off by the stop: it had not ended 1\\.\\d?s?`));
    const answered = await fetch(`http://127.0.0.1:${externalPort(dir)}/`, { signal: AbortSignal.timeout(2_000) }).then(
      () => 'answered',
      (error: unknown) => `no answer (${String(error instanceof Error ? (error.cause ?? error) : error)})`,
    );
    assert.match(answered, /ECONNREFUSED/, `the external after serve exited: ${answered}`);
  } finally {
    // Left to end by itself: a kill would leave the external it started running.
    await Promise.race([serving.exited, pause(45_000)]);
    await serving.kill();
    rmSync(dir, { recursive: true, force: true });
  }
});
