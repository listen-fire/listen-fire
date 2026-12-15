// E17: a judge module whose code computes for ever, in `listen-fire serve`. A webhook's run waits on the
// judgment; its sender gives up after 3 s. The server goes on answering, a second webhook's run starts,
// and the first run keeps its lease while listen-fire still waits for the judge (615 s, far beyond this
// test). The judgment's own deadline, and what a retired or overrun copy does, are proved with short
// deadlines in crates/module-component (tests/role.rs, tests/hello.rs) and crates/lf (kept_module.rs).

import assert from 'node:assert/strict';
import { createHmac } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, test } from 'node:test';
import { stringify } from 'yaml';
import { z } from 'zod';

import { served } from './example';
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
  const serving = await served(at.dir, [], at.env);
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
  } finally {
    // A stop waits for the runs in flight, and these wait on the judge for ten minutes.
    await Promise.race([serving.stop(), pause(15_000).then(() => serving.kill())]);
  }
});
