// limiter=@lf/postgres and a module counted "one at a time" (counted_module/serve.mjs): a one shot
// command (`run --event`, `drain --until-idle`) sends the release of its last call's place before
// it exits, so the limiter's table holds no place after it and the next run is not held. Before,
// the release was handed to the runtime and never sent, and the next run waited, saying nothing,
// for the place to lapse (15 minutes; LIMITER-ATTACK-RECHECK.md, finding N1).
//
// The database is `LF_TEST_POSTGRES_URL`, a throwaway Postgres 16 with nothing else in it, its
// address ending `?sslmode=disable`, as in limiter_module_postgres.test.ts.

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { parse, stringify } from 'yaml';

import { lf } from '../interactive';
import { postgresLimiterProject, type RoleModuleProject } from '../role_module';
import { after, POSTGRES_URL, test } from './pg';

const URL_GIVEN: string = POSTGRES_URL;

const CACHE = mkdtempSync(join(tmpdir(), 'lf-limiter-exit-cache-'));
/** A second run held by a place left behind waits for its lapse: minutes, not seconds. */
const NEXT_RUN_MS = 10_000;

function psql(sql: string): string[][] {
  const run = spawnSync('psql', [URL_GIVEN, '-X', '-q', '-A', '-t', '-F', '\t', '-v', 'ON_ERROR_STOP=1', '-c', sql], { encoding: 'utf8' });
  if (run.error !== undefined || run.status !== 0) throw new Error(`psql failed: ${run.error?.message ?? run.stderr}`);
  return run.stdout
    .split('\n')
    .filter((line) => line !== '')
    .map((line) => line.split('\t'));
}

/** Every place the limiter's table holds, over all its keys. */
function placesHeld(schema: string): number {
  return Number(psql(`select coalesce(sum((select count(*) from jsonb_object_keys(held))), 0) from "${schema}".limits`)[0]?.[0]);
}

const projects: RoleModuleProject[] = [];
const schemas: string[] = [];
// Runs whether the tests passed or not: the collector's scan reads every schema of the database, and a schema left
// here breaks a scan made by a role that cannot read it.
after(async () => {
  await Promise.all(projects.map((at) => at.close()));
  for (const schema of schemas) psql(`drop schema if exists "${schema}" cascade`);
});

/** The limiter project, with the counted module written to by a listen on the example's companies. */
async function countedProject(): Promise<{ at: RoleModuleProject; schema: string }> {
  const schema = `lf_limiter_exit_${randomUUID().replace(/-/g, '').slice(0, 12)}`;
  schemas.push(schema);
  const at = await postgresLimiterProject(URL_GIVEN, { schema, cacheDir: CACHE });
  projects.push(at);
  const folder = join(at.dir, 'externals/notes');
  mkdirSync(folder, { recursive: true });
  copyFileSync(resolve(__dirname, '../counted_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: notes\nkind: adapter\ncommand: [node, serve.mjs]\n');
  const secretsPath = join(at.dir, '.lf/secrets.yaml');
  const secrets: unknown = parse(readFileSync(secretsPath, 'utf8'));
  if (typeof secrets !== 'object' || secrets === null) throw new Error('.lf/secrets.yaml is not a mapping');
  writeFileSync(secretsPath, stringify({ ...secrets, alpha_notes: { module: 'notes', credential: 'workspace', workspace: 'alpha' } }), { mode: 0o600 });
  rmSync(join(at.dir, 'movements/companies.mvt'));
  writeFileSync(
    join(at.dir, 'movements/notes.mvt'),
    `import { acme_crm, notes } from adapters
import { acme, alpha_notes } from credentials

crm = connect acme_crm using acme
alpha = connect notes using alpha_notes

function note(company: <crm-[:Company]->>) {
  write alpha-[:Note]-> { Title: company.Name }
}

listen to crm-[:Company]-> fire note
`,
  );
  return { at, schema };
}

async function timed(at: RoleModuleProject, args: string[]): Promise<{ code: number; out: string; tookMs: number }> {
  const started = Date.now();
  const done = await lf(at.dir, args, { env: at.env }).done;
  return { ...done, tookMs: Date.now() - started };
}

test('run --event: the limiter table holds no place after the process exits, and a second run right after it is not held', async () => {
  const { at, schema } = await countedProject();
  const first = await timed(at, ['run', '--event', 'events/company_created.json']);
  assert.equal(first.code, 0, first.out);
  assert.equal(placesHeld(schema), 0, 'places held after the first run exited');
  const second = await timed(at, ['run', '--event', 'events/company_created.json']);
  assert.equal(second.code, 0, second.out);
  assert.ok(second.tookMs < NEXT_RUN_MS, `the second run took ${second.tookMs} ms:\n${second.out}`);
  assert.equal(placesHeld(schema), 0, 'places held after the second run exited');
});

test('drain --until-idle: the limiter table holds no place after the process exits', async () => {
  const { at, schema } = await countedProject();
  const ran = await timed(at, ['run', '--event', 'events/company_created.json']);
  assert.equal(ran.code, 0, ran.out);
  psql(`update "${schema}".limits set held = '{}'::jsonb`);
  const drained = await timed(at, ['drain', '--until-idle', '--max-seconds', '20']);
  assert.equal(drained.code, 0, drained.out);
  assert.ok(drained.tookMs < NEXT_RUN_MS, `the drain took ${drained.tookMs} ms:\n${drained.out}`);
  assert.equal(placesHeld(schema), 0, 'places held after drain exited');
});
