// E24: `listen-fire serve` stopped while a judge's four asked model calls are still held by the vendor
// prints one warning line for each call, naming the judge and the run, as the one shot commands do.
// The run waits on its judgment, which waits on the calls; the fake vendor on loopback never answers.

import assert from 'node:assert/strict';
import { createHmac } from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, test } from 'node:test';
import { stringify } from 'yaml';
import { z } from 'zod';

import { externalPort, served } from './example';
import { roleModulesProject, type RoleModule, type RoleModuleProject } from './role_module';

const REPOSITORY = resolve(__dirname, '../../../..');
process.env.LF_SERVE_MODULE ??= join(REPOSITORY, 'apps/cli/node_modules/.bin/serve-module');
const MODULE_KIT = join(REPOSITORY, 'packages/module-kit');

const opened: Array<{ close(): Promise<void> | void }> = [];
after(async () => {
  await Promise.all(opened.map((o) => o.close()));
});

const pause = (ms: number) => new Promise((waited) => setTimeout(waited, ms));

/** A Messages API that takes every request and never answers it: the calls stay running until the
 *  connection closes, which is recorded. */
async function holdingVendor(): Promise<{ url: string; received: number; closed: number }> {
  const state = { url: '', received: 0, closed: 0 };
  const server = createServer((request) => {
    state.received += 1;
    request.resume();
    request.socket.on('close', () => (state.closed += 1));
  });
  await new Promise<void>((ready) => server.listen(0, '127.0.0.1', ready));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object', 'the fake listens on a port');
  opened.push({ close: () => void (server.closeAllConnections(), server.close()) });
  state.url = `http://127.0.0.1:${address.port}`;
  return state;
}

function modelsModule(baseUrl: string): RoleModule {
  const at = join(REPOSITORY, 'role-modules/models-anthropic');
  const { lf: declared } = z.object({ lf: z.object({ name: z.string(), role: z.string(), component: z.string(), reaches: z.array(z.string()).default([]) }) }).parse(JSON.parse(readFileSync(join(at, 'package.json'), 'utf8')));
  return {
    wasm: join(at, declared.component),
    written: `${declared.role}=${declared.name}`,
    manifest: { name: declared.name, protocol: 2, protocolMinor: 0, runs: 'component', reaches: declared.reaches, role: declared.role, capabilities: [] },
    settings: { api_key: 'sk-ant-test-key-not-real-e24', base_url_override: baseUrl },
    listed: declared.reaches,
  };
}

/** The kit's fixture judge (`node build.mjs asking`) in its mode `four`: four asks at once, waited for. */
function fourAskingJudge(): RoleModule {
  const wasm = join(MODULE_KIT, '__test__/fixtures/models-echo/asker.wasm');
  assert.ok(existsSync(wasm), `${wasm} is not built: run node packages/module-kit/__test__/fixtures/models-echo/build.mjs asking`);
  const manifest = { name: '@acme/asker', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], role: 'judge', capabilities: ['models'] };
  return { wasm, written: 'judge=@acme/asker', manifest, settings: { mode: 'four' } };
}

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

async function judgedProject(vendor: string): Promise<RoleModuleProject> {
  const made = await roleModulesProject([modelsModule(vendor), fourAskingJudge()]);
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

function runsRunning(dir: string): string[] {
  const db = new DatabaseSync(join(dir, '.lf', 'state.db'), { readOnly: true });
  try {
    return z.array(z.object({ id: z.string() })).parse(db.prepare("select id from run where status = 'running'").all()).map(({ id }) => id);
  } finally {
    db.close();
  }
}

/** How the stop is made: the signals sent, and the wait `LF_SERVE_STOP_WAIT_MS` gives the runs. */
interface Stopping {
  wait: string;
  /** A second signal sent this long after the first, if any. */
  again?: number;
}

async function stoppedWithCallsHeld(stopping: Stopping): Promise<void> {
  const vendor = await holdingVendor();
  const at = await judgedProject(vendor.url);
  const serving = await served(at.dir, [], { ...at.env, LF_SERVE_STOP_WAIT_MS: stopping.wait });
  let stopped = false;
  try {
    const body = JSON.stringify({ companies: [{ id: 'c-1', Name: 'Company c-1' }] });
    const signature = createHmac('sha256', 'dev-acme-webhook-secret').update(body).digest('hex');
    // The sender gives up at once: the run goes on without it.
    void fetch(`http://127.0.0.1:${serving.port}/hooks/acme_crm/acme`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-listen-fire-signature': signature },
      body,
      signal: AbortSignal.timeout(2_000),
    }).catch(() => undefined);
    for (let waited = 0; vendor.received < 4 && waited < 40_000; waited += 250) await pause(250);
    assert.equal(vendor.received, 4, `the vendor holds the judge's four calls:\n${serving.lines.join('\n')}`);
    const [run] = runsRunning(at.dir);
    assert.ok(run !== undefined, 'the run is running');

    serving.signal('SIGTERM');
    if (stopping.again !== undefined) {
      await pause(stopping.again);
      serving.signal('SIGINT');
    }
    const exited = await Promise.race([serving.exited.then(() => true), pause(30_000).then(() => false)]);
    stopped = exited;
    assert.ok(exited, `serve had not exited 30 s after SIGTERM:\n${serving.lines.join('\n')}`);
    console.log(`the vendor saw ${vendor.received} requests and ${vendor.closed} closed connections by the time serve exited`);
    const warned = serving.lines.filter((line) => line.includes('was still running when listen-fire exited'));
    assert.equal(warned.length, 4, `one warning for each call:\n${serving.lines.join('\n')}`);
    for (const line of warned) {
      assert.match(line, new RegExp(`a model call the judge module judge=@acme/asker asked for the run ${run} was still running`));
    }
    assert.equal(serving.lines.filter((line) => line.includes('cut off by the stop')).length, 1, serving.lines.join('\n'));
    const answered = await fetch(`http://127.0.0.1:${externalPort(at.dir)}/`, { signal: AbortSignal.timeout(2_000) }).then(
      () => 'answered',
      (error: unknown) => `no answer (${String(error instanceof Error ? (error.cause ?? error) : error)})`,
    );
    assert.match(answered, /ECONNREFUSED/, `the external after serve exited: ${answered}`);
  } finally {
    // A kill would leave the helper process the server started running.
    if (!stopped) await Promise.race([serving.exited, pause(30_000)]);
    await serving.kill();
  }
}

test('a stop at the end of its wait warns of each model call a judge asked for that the vendor still holds, naming the judge and the run', { timeout: 120_000 }, () => stoppedWithCallsHeld({ wait: '1500' }));

test('a stop with no wait warns of each held model call', { timeout: 120_000 }, () => stoppedWithCallsHeld({ wait: '0' }));

test('a second stop signal ends the wait and the held model calls are warned of', { timeout: 120_000 }, () => stoppedWithCallsHeld({ wait: '20000', again: 1_000 }));
