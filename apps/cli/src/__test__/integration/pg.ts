// The Postgres database the integration tests here run against: the test
// database (`LF_TEST_POSTGRES_URL`, a throwaway one: there is no default
// address, because a default would reach whatever else listens on the
// machine), reached with `psql` for what a test sets up and clears. Each test
// owns one fresh team, and every row it leaves is that team's.

import { spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { after as nodeAfter, before as nodeBefore, test as nodeTest } from 'node:test';
import { lfBinary } from '../lf_bin';

const given = process.env.LF_TEST_POSTGRES_URL;
const configured = given !== undefined && given !== '';

/** A database of this file's own, inside the server the variable names: test files run side by side, and what one
 *  creates, counts or scans (schemas, sessions, DDL) must not be seen by another. Dropped when the file's process ends,
 *  however its tests ended. */
function ownDatabase(server: string): string {
  const name = `lf_test_${randomUUID().replace(/-/g, '').slice(0, 12)}`;
  const own = new URL(server);
  own.pathname = `/${name}`;
  psqlOn(server, `create database "${name}"`);
  process.on('exit', () => {
    spawnSync('psql', [server, '-X', '-q', '-c', `drop database if exists "${name}" with (force)`], { encoding: 'utf8' });
  });
  return own.toString();
}

export const POSTGRES_URL: string = configured ? ownDatabase(given) : '';

if (!configured) console.log('skipped, every Postgres test in this file: LF_TEST_POSTGRES_URL is not set (the address of a throwaway Postgres 16, ending ?sslmode=disable)');

const noHook: typeof nodeAfter = () => {};

/** The test runner's own `test`, `before` and `after`, which skip or do nothing
 *  while no database is named, so that no connection is ever opened. */
export const test = configured ? nodeTest : nodeTest.skip;
export const before = configured ? nodeBefore : noHook;
export const after = configured ? nodeAfter : noHook;

/** One statement's rows, tab-separated, through psql. Throws when it fails. */
export function psql(sql: string): string[][] {
  return psqlOn(POSTGRES_URL, sql);
}

function psqlOn(url: string, sql: string): string[][] {
  const run = spawnSync('psql', [url, '-X', '-q', '-A', '-t', '-F', '\t', '-v', 'ON_ERROR_STOP=1', '-c', sql], { encoding: 'utf8' });
  if (run.error !== undefined || run.status !== 0) throw new Error(`psql failed: ${run.error?.message ?? run.stderr}`);
  return run.stdout
    .split('\n')
    .filter((line) => line !== '')
    .map((line) => line.split('\t'));
}

let schemaReady = false;

/** listen-fire's own schema (`lf.*`), as the Postgres store's setup creates it: the
 *  contract bridge runs that setup before it listens, so it is done once the
 *  bridge says where it listens (and the bridge is then stopped). */
function ensureLfSchema(): void {
  if (schemaReady) return;
  const setup = spawnSync(lfBinary(), ['--contract-store', POSTGRES_URL, '--listen', '0'], { encoding: 'utf8', timeout: 15_000 });
  if (!setup.stdout.includes('listening ')) throw new Error(`the lf schema's setup failed: ${setup.error?.message ?? setup.stderr}`);
  schemaReady = true;
}

/** A fresh team, and how to clear every row it left. */
export function freshTeam(): { team: string; clear(): void } {
  ensureLfSchema();
  const team = randomUUID();
  return {
    team,
    clear() {
      // The run's live state goes with its trigger_run row (ON DELETE CASCADE).
      psql(`delete from lf.trigger_run where team_id = '${team}';
            delete from lf.work where team_id = '${team}';
            delete from lf.park_library_source where team_id = '${team}';
            delete from lf.inbound_checkpoint where team_id = '${team}';
            delete from lf.event_receipt where team_id = '${team}';
            delete from lf.delivery where team_id = '${team}';
            delete from lf.module_processes where team_id = '${team}';
            delete from lf.module_state where team_id = '${team}';
            delete from lf.module_state_usage where team_id = '${team}';`);
    },
  };
}
