// limiter=@lf/postgres (role-modules/limiter-postgres), the built WebAssembly module, against a
// real Postgres: every call goes through listen-fire's limiter bridge (`--contract-limiter-slot`)
// over a project that installed and connected the module, never to the statements directly. psql
// is used only to see the rows, hold a row or a lock, and end a session, as the trial did.
//
// The database is `LF_TEST_POSTGRES_URL`, a throwaway Postgres 16 with nothing else in it; there is
// no default. It ends `?sslmode=disable`: the container has no TLS, and the module sends no plain
// text unless the address says so. `LF_TEST_POSTGRES_CONTAINER` names its Docker container, for
// the case that restarts it; without it that case is skipped.
//
// One bridge is one listen-fire process, which asks its module one call at a time; callers at once
// are several bridges, each with its own instance of the module and its one connection. Calls
// forced to overlap in one instance are crates/lf's kept_module/postgres.rs.
// The bounds are the trial's (plans' DESIGN-token-bucket-3.md, section 3), checked by
// limiter_bounds.ts, whose own tests show each check failing on its bound.

import assert from 'node:assert/strict';
import { spawn, spawnSync, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { limiterContractCases } from 'movement-engine/services/limiter/contract';
import type { LimitGrant, LimitRequest } from 'movement-engine/services/limiter/limiter';
import { RpcLimiter } from 'movement-engine/services/limiter/rpc_limiter';

import { lfBinary } from '../lf_bin';
import { mostInWindow, replayBreach, throttleBreach, totalBreach, windowBreach, type Seen } from '../limiter_bounds';
import { postgresLimiterProject, type RoleModuleProject } from '../role_module';
import { after, before, POSTGRES_URL, test } from './pg';

const URL_GIVEN: string = POSTGRES_URL;
const CONTAINER = process.env.LF_TEST_POSTGRES_CONTAINER;
const NO_CONTAINER = CONTAINER === undefined || CONTAINER === '' ? 'LF_TEST_POSTGRES_CONTAINER is not set: this case restarts the server' : undefined;

const APPLICATION = 'listen-fire limiter=@lf/postgres';
/** Bridges asking at once. */
const CALLERS = 8;
const HOLD_MS = 60_000;
/** How long the module's statements wait for a row another session holds. */
const LOCK_TIMEOUT_MS = 500;

const CACHE = mkdtempSync(join(tmpdir(), 'lf-limiter-pg-cache-'));
process.env.LF_CACHE_DIR = CACHE;

function psql(sql: string, url = URL_GIVEN): string[][] {
  const run = spawnSync('psql', [url, '-X', '-q', '-A', '-t', '-F', '\t', '-v', 'ON_ERROR_STOP=1', '-c', sql], { encoding: 'utf8' });
  if (run.error !== undefined || run.status !== 0) throw new Error(`psql failed: ${run.error?.message ?? run.stderr}`);
  return run.stdout
    .split('\n')
    .filter((line) => line !== '')
    .map((line) => line.split('\t'));
}

function one(sql: string): string {
  const value = psql(sql)[0]?.[0];
  assert.ok(value !== undefined, `${sql} answered no row`);
  return value;
}

function nth<T>(items: readonly T[], i: number): T {
  const item = items[i];
  assert.ok(item !== undefined, `no item ${i} of ${items.length}`);
  return item;
}

/** A transaction a session begins holds its locks until it commits. */
class Session {
  private readonly child: ChildProcessWithoutNullStreams;
  private out = '';
  private marks = 0;
  readonly pid: number;

  private constructor(child: ChildProcessWithoutNullStreams, pid: number) {
    this.child = child;
    this.pid = pid;
  }

  static async open(): Promise<Session> {
    const child = spawn('psql', [URL_GIVEN, '-X', '-q', '-A', '-t', '-v', 'ON_ERROR_STOP=0']);
    const opening = new Session(child, 0);
    child.stdout.on('data', (chunk: Buffer) => (opening.out += chunk.toString()));
    child.stderr.on('data', (chunk: Buffer) => (opening.out += chunk.toString()));
    const pid = Number(await opening.run('select pg_backend_pid();'));
    const session = new Session(child, pid);
    child.stdout.removeAllListeners('data');
    child.stderr.removeAllListeners('data');
    child.stdout.on('data', (chunk: Buffer) => (session.out += chunk.toString()));
    child.stderr.on('data', (chunk: Buffer) => (session.out += chunk.toString()));
    return session;
  }

  async run(sql: string): Promise<string> {
    const mark = `--done ${++this.marks}--`;
    const from = this.out.length;
    this.child.stdin.write(`${sql}\n\\echo ${mark}\n`);
    for (let waited = 0; !this.out.includes(mark, from); waited += 5) {
      if (waited > 30_000) throw new Error(`psql did not finish ${sql}: ${this.out.slice(from)}`);
      await sleep(5);
    }
    return this.out.slice(from, this.out.indexOf(mark, from)).trim();
  }

  close(): void {
    this.child.stdin.end();
  }
}

/** `watcher` is a session outside any transaction: one inside a transaction reads
 *  pg_stat_activity as it was when the transaction first read it. */
async function moduleSessionsWaiting(watcher: Session, options: { count: number; withinMs: number }): Promise<void> {
  const { count, withinMs } = options;
  let waiting = 0;
  for (const started = Date.now(); waiting < count && Date.now() - started < withinMs; ) {
    waiting = Number(await watcher.run(`select count(*) from pg_stat_activity where application_name = '${APPLICATION}' and datname = current_database() and wait_event_type = 'Lock';`));
  }
  assert.equal(waiting, count, `${waiting} of the module's sessions were seen waiting on a lock within ${withinMs}ms`);
}

function bridge(at: RoleModuleProject): RpcLimiter {
  return new RpcLimiter(lfBinary(), ['--contract-limiter-slot', '--dir', at.dir]);
}

const opened: RpcLimiter[] = [];

async function bridges(at: RoleModuleProject, count: number): Promise<RpcLimiter[]> {
  const made = Array.from({ length: count }, () => bridge(at));
  opened.push(...made);
  await Promise.all(made.map((limiter) => limiter.open()));
  return made;
}

async function oneBridge(at: RoleModuleProject): Promise<RpcLimiter> {
  return nth(await bridges(at, 1), 0);
}

async function closed(limiters: readonly RpcLimiter[]): Promise<void> {
  await Promise.all(limiters.map((limiter) => limiter.close()));
}

const projects: RoleModuleProject[] = [];

function freshSchema(): string {
  return `lf_limiter_test_${randomUUID().replace(/-/g, '').slice(0, 12)}`;
}

async function limiterProject(schema = freshSchema()): Promise<{ at: RoleModuleProject; schema: string }> {
  const at = await postgresLimiterProject(URL_GIVEN, { schema, cacheDir: CACHE });
  projects.push(at);
  return { at, schema };
}

function key(name: string): string {
  return `${name}:${randomUUID()}`;
}

function ask(limits: LimitRequest['limits'], extra: Partial<LimitRequest> = {}): LimitRequest {
  return { key: key('caller'), cost: 1, limits, holdMs: HOLD_MS, ...extra };
}

function messageOf(error: unknown): string {
  return String(Reflect.get(Object(error), 'message'));
}

function moduleSessions(): number {
  return Number(one(`select count(*) from pg_stat_activity where application_name = '${APPLICATION}' and datname = current_database()`));
}

/** The backend pids of the module's sessions: a count cannot tell a connection kept from one remade. */
function moduleSessionPids(): string[] {
  return psql(`select pid from pg_stat_activity where application_name = '${APPLICATION}' and datname = current_database() order by pid`).map((row) => nth(row, 0));
}

/** The container named by LF_TEST_POSTGRES_CONTAINER, once it is seen to publish the address
 *  LF_TEST_POSTGRES_URL names: restarting or reading the log of another would touch other work. */
function container(): string {
  assert.ok(CONTAINER !== undefined && CONTAINER !== '', 'LF_TEST_POSTGRES_CONTAINER is not set');
  const { hostname, port } = new URL(URL_GIVEN);
  const published = spawnSync('docker', ['port', CONTAINER, '5432/tcp'], { encoding: 'utf8' });
  const addresses = published.status === 0 ? published.stdout.split('\n').filter((line) => line !== '') : [];
  // Docker publishes on every interface unless told one; the port still names this container alone.
  const names = hostname === 'localhost' ? ['localhost', '127.0.0.1'] : [hostname];
  if (!names.some((name) => [`${name}:${port}`, `0.0.0.0:${port}`, `[::]:${port}`].some((address) => addresses.includes(address)))) {
    throw new Error(`the container ${CONTAINER} does not publish ${hostname}:${port}, the address LF_TEST_POSTGRES_URL names (it publishes ${addresses.join(', ') || 'nothing'}); refused`);
  }
  return CONTAINER;
}

function row(schema: string, limit: string): { tokens: number; at: number } {
  const [tokens, at] = psql(`select tokens, at from "${schema}".limits where key = '${limit}'`)[0] ?? [];
  return { tokens: Number(tokens), at: Number(at) };
}

/** Each caller waits for the instant a refusal names, as listen-fire's own callers do. */
async function greedy(limiters: readonly RpcLimiter[], options: { request: (i: number) => LimitRequest; end: number; startAfter?: (i: number) => number }): Promise<Seen[]> {
  const grants: Seen[] = [];
  await Promise.all(
    limiters.map(async (limiter, i) => {
      await sleep(options.startAfter?.(i) ?? 0);
      while (Date.now() < options.end) {
        const before = Date.now();
        const answer = await limiter.acquire(options.request(i));
        if (answer.granted) grants.push({ before, after: Date.now() });
        else await sleep(Math.max(0, Math.min(Date.parse(answer.retryAt), options.end) - Date.now()));
      }
    }),
  );
  return grants;
}

/** The trial's sizes: 95% of calls usable; a bucket of `burst` or a quarter, at least 1. */
function bucketOf(rate: { calls: number; perMs: number; burst?: number }): { bucket: number; refill: number; ratePerMs: number } {
  const usable = rate.calls - rate.calls * 0.05;
  const bucket = rate.burst ?? Math.max(1, usable * 0.25);
  const refill = Math.max(1, usable - bucket);
  return { bucket, refill, ratePerMs: refill / rate.perMs };
}

let main: { at: RoleModuleProject; schema: string };

before(async () => {
  main = await limiterProject();
});

after(async () => {
  await closed(opened);
  await Promise.all(projects.map((project) => project.close()));
  for (const schema of psql(`select nspname from pg_namespace where nspname like 'lf_limiter_test_%'`)) psql(`drop schema if exists "${schema[0]}" cascade`);
});

test('connect sets a fresh schema up: Postgres 16 takes the setup statements as the module sends them', { timeout: 10_000 }, () => {
  assert.equal(one(`select to_regclass('"${main.schema}".limits') is not null and to_regclass('"${main.schema}".throttles') is not null`), 't');
  assert.equal(moduleSessions(), 0, 'connect let its connections go when it was done');
});

test('one acquire, one release and one throttle: typed arrays with nulls and the JSON operators reach the rows', { timeout: 30_000 }, async () => {
  const limiter = await oneBridge(main.at);
  const [rate, place] = [key('rate'), key('place')];
  const grant = await limiter.acquire(ask([{ key: rate, calls: 900, perMs: 60_000 }, { key: place, concurrent: 2 }]));
  assert.ok(grant.granted, JSON.stringify(grant));
  const [tokens, bucket, held] = psql(`select tokens, bucket, held ? '${grant.permit}' from "${main.schema}".limits where key = '${rate}'`)[0] ?? [];
  assert.equal(Number(bucket), 213.75);
  assert.ok(Math.abs(Number(tokens) - 212.75) < 0.01, `tokens ${tokens}`);
  assert.equal(held, 'f', 'a rate alone holds no place');
  assert.equal(one(`select held ? '${grant.permit}' from "${main.schema}".limits where key = '${place}'`), 't');
  assert.equal(one(`select bucket is null and rate is null from "${main.schema}".limits where key = '${place}'`), 't');

  const onlyPlace = await limiter.acquire(ask([{ key: place, concurrent: 2 }]));
  assert.ok(onlyPlace.granted);
  assert.ok(!(await limiter.acquire(ask([{ key: place, concurrent: 2 }]))).granted, 'two places held');
  await limiter.release(grant.permit);
  assert.equal(one(`select held ? '${grant.permit}' from "${main.schema}".limits where key = '${place}'`), 'f');
  assert.ok((await limiter.acquire(ask([{ key: place, concurrent: 2 }]))).granted, 'the place released is free');

  const throttled = key('throttled');
  const until = new Date(Date.now() + 60_000).toISOString();
  await limiter.throttle({ key: throttled, until });
  // The wire carries how long, which the module adds to the database's clock: 60 s from its now.
  const heldFor = Number(one(`select until_at - extract(epoch from clock_timestamp()) * 1000 from "${main.schema}".throttles where key = '${throttled}'`));
  assert.ok(heldFor > 58_000 && heldFor <= 60_000, `held for ${heldFor} ms more`);
  const refused = await limiter.acquire(ask([], { key: throttled }));
  assert.ok(!refused.granted && Date.parse(refused.retryAt) >= Date.parse(until) - 2_000, JSON.stringify(refused));
});

/** The lock timeout's effect: an acquire on a row psql holds is refused within about a second,
 *  never an error, and its connection serves the next call once the row is free. */
async function aHeldRowIsRefusedWithinASecond(limiter: RpcLimiter, schema: string): Promise<void> {
  const held = key('held');
  const request = ask([{ key: held, calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  const sessions = moduleSessionPids();
  const holder = await Session.open();
  try {
    await holder.run(`begin; select 1 from "${schema}".limits where key = '${held}' for update;`);
    const asked = Date.now();
    const answer = await limiter.acquire(request);
    const took = Date.now() - asked;
    assert.ok(!answer.granted, 'refused while the row is held');
    console.log(`a held row: refused after ${took}ms, retryAt ${Date.parse(answer.retryAt) - asked}ms after the request`);
    // A wait for a row is two lock waits of 500 ms; the bridge's own time is the rest.
    assert.ok(took <= 1_300, `refused after ${took}ms`);
    const wait = Date.parse(answer.retryAt) - asked;
    assert.ok(wait >= 400 && wait <= 1_700, `retryAt ${wait}ms after the request`);
    await holder.run('commit;');
  } finally {
    holder.close();
  }
  assert.ok((await limiter.acquire(request)).granted, 'the connection serves the next call');
  assert.deepEqual(moduleSessionPids(), sessions, 'on the connections it had');
}

/** The statement timeout's effect: a trigger the test adds to its own schema's limits table sleeps
 *  11 s in the acquire's update, so the statement reaches the module's 10 s limit. The call fails
 *  with the module's text, and the same connection serves the next call once the trigger is gone. */
async function aStatementPastTenSecondsFails(limiter: RpcLimiter, schema: string): Promise<void> {
  const slow = key('slow');
  const request = ask([{ key: slow, calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  const sessions = moduleSessionPids();
  psql(`create function "${schema}".sleep_eleven() returns trigger language plpgsql as $$ begin perform pg_sleep(11); return new; end $$;
        create trigger sleep_eleven before update on "${schema}".limits for each row when (new.key = '${slow}') execute function "${schema}".sleep_eleven();`);
  try {
    const asked = Date.now();
    const failed = await limiter.acquire(request).then(
      (answer) => `answered ${JSON.stringify(answer)}`,
      (error: unknown) => messageOf(error),
    );
    const took = Date.now() - asked;
    console.log(`a statement past 10 s: after ${took}ms, ${failed}`);
    assert.match(failed, /^limiter\.acquire: module_error — /, 'the module answers with its module_error code');
    assert.match(failed, /: the database refused a statement: the statement ran past this module's 10 s limit, or was cancelled \(SQLSTATE 57014\)$/);
    // The trigger sleeps 11 s: an error at all shows the statement was cut, so only the lower bound is a time.
    assert.ok(took >= 9_900, `the statement ended after ${took}ms, before the 10 s limit`);
  } finally {
    psql(`drop trigger sleep_eleven on "${schema}".limits; drop function "${schema}".sleep_eleven();`);
  }
  assert.ok((await limiter.acquire(request)).granted, 'the connection serves the next call');
  assert.deepEqual(moduleSessionPids(), sessions, 'on the connection it had');
}

test("a row another session holds makes an acquire a refusal within about a second, and the module's connection serves the next call", { timeout: 30_000 }, async () => {
  await aHeldRowIsRefusedWithinASecond(await oneBridge(main.at), main.schema);
});

test('a statement that runs past 10 s fails its call as the statement timeout, and the connection serves the next call', { timeout: 60_000 }, async () => {
  const { at, schema } = await limiterProject();
  await aStatementPastTenSecondsFails(await oneBridge(at), schema);
});

test('after the database restarts, an acquire on the connection it closed fails as the database, the next is granted on a new connection, which holds the lock timeout and the statement timeout', { skip: NO_CONTAINER, timeout: 120_000 }, async () => {
  const restarting = container();
  const { at, schema } = await limiterProject();
  const limiter = await oneBridge(at);
  const request = ask([{ key: key('restart'), calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  const restarted = spawnSync('docker', ['restart', restarting], { encoding: 'utf8' });
  assert.equal(restarted.status, 0, restarted.stderr);
  await assert.rejects(limiter.acquire(request), (error: unknown) => {
    assert.match(messageOf(error), /the database: /);
    return true;
  });
  let granted = false;
  for (const started = Date.now(); !granted && Date.now() - started < 20_000; ) {
    granted = await limiter.acquire(request).then(
      (answer) => answer.granted,
      async () => (await sleep(250), false),
    );
  }
  assert.ok(granted, 'granted once the database is back');
  await aHeldRowIsRefusedWithinASecond(limiter, schema);
  await aStatementPastTenSecondsFails(limiter, schema);
});

test('case 4: a row held 6 s costs each acquire on it a refusal within twice the lock timeout, the other limit is served, and no session is left waiting', { timeout: 60_000 }, async () => {
  const limiters = await bridges(main.at, CALLERS + 1);
  const first = nth(limiters, 0);
  const [held, free] = [{ key: key('held'), calls: 600, perMs: 60_000 }, { key: key('free'), calls: 10, perMs: 1_000 }];
  assert.ok((await first.acquire(ask([held]))).granted && (await first.acquire(ask([free]))).granted);
  const holder = await Session.open();
  const onHeld = { answers: 0, errors: 0, longest: 0 };
  const onFree = { grants: 0, errors: 0, longest: 0 };
  let waitingAfter = -1;
  try {
    await holder.run(`begin; select 1 from "${main.schema}".limits where key = '${held.key}' for update;`);
    const end = Date.now() + 6_000;
    const heldCaller = async (limiter: RpcLimiter) => {
      while (Date.now() < end) {
        const asked = Date.now();
        const answer = await limiter.acquire(ask([held])).catch(() => undefined);
        onHeld.longest = Math.max(onHeld.longest, Date.now() - asked);
        if (answer === undefined || answer.granted) onHeld.errors++;
        else {
          onHeld.answers++;
          await sleep(Math.max(0, Math.min(Date.parse(answer.retryAt), end) - Date.now()));
        }
      }
    };
    const freeCaller = async (limiter: RpcLimiter) => {
      while (Date.now() < end) {
        const asked = Date.now();
        const answer = await limiter.acquire(ask([free])).catch(() => undefined);
        if (answer === undefined) onFree.errors++;
        else if (answer.granted) {
          onFree.grants++;
          onFree.longest = Math.max(onFree.longest, Date.now() - asked);
        } else await sleep(Math.max(0, Math.min(Date.parse(answer.retryAt), end) - Date.now()));
      }
    };
    await Promise.all([...limiters.slice(0, CALLERS).map(heldCaller), freeCaller(nth(limiters, CALLERS))]);
    await holder.run('commit;');
    await sleep(300);
    waitingAfter = Number(one(`select count(*) from pg_stat_activity where application_name = '${APPLICATION}' and datname = current_database() and wait_event_type = 'Lock'`));
  } finally {
    holder.close();
  }
  console.log(`case 4: ${JSON.stringify({ onHeld, onFree, waitingAfter })}`);
  assert.equal(onHeld.errors, 0, 'every acquire on the held row was refused, none granted or failed');
  assert.ok(onHeld.answers > 0);
  assert.ok(onHeld.longest <= 2 * LOCK_TIMEOUT_MS + 300, `an acquire on the held row took ${onHeld.longest}ms (bound 1,100 ms and 200 ms for the bridge)`);
  assert.ok(onFree.errors === 0 && onFree.grants > 0 && onFree.longest <= 1_000, `the other limit: ${JSON.stringify(onFree)}`);
  assert.equal(waitingAfter, 0, 'no session of the module waits on a lock after the commit');
});

test('a statement cancelled while it runs (57014) fails its call, and the connection serves the next call', { timeout: 30_000 }, async () => {
  const limiter = await oneBridge(main.at);
  const held = key('cancelled');
  const request = ask([{ key: held, calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  const sessions = moduleSessionPids();
  const holder = await Session.open();
  const canceller = await Session.open();
  try {
    await holder.run(`begin; select 1 from "${main.schema}".limits where key = '${held}' for update;`);
    const acquiring = limiter.acquire(request).then(
      () => 'answered',
      (error: unknown) => messageOf(error),
    );
    let cancelled = '0';
    for (const started = Date.now(); cancelled === '0' && Date.now() - started < 400; ) {
      cancelled = await canceller.run(`select count(pg_cancel_backend(pid)) from pg_stat_activity where application_name = '${APPLICATION}' and datname = current_database() and wait_event_type = 'Lock';`);
    }
    assert.equal(cancelled, '1', 'the acquire was seen waiting, and cancelled');
    assert.match(await acquiring, /: the database refused a statement: the statement ran past this module's 10 s limit, or was cancelled \(SQLSTATE 57014\)$/);
    await holder.run('commit;');
  } finally {
    holder.close();
    canceller.close();
  }
  assert.ok((await limiter.acquire(request)).granted, 'the connection serves the next call');
  assert.deepEqual(moduleSessionPids(), sessions, 'on the connection it had');
});

// psql's uncommitted `create schema` holds back both setups until it rolls back: the two are seen
// waiting at once, then race for the schema.
test('case 7a: two setups at once on a fresh schema, held back together and let go together, ten times, all succeed', { timeout: 180_000 }, async () => {
  const { at, schema } = await limiterProject();
  let failed = 0;
  const errors = new Set<string>();
  const [holder, watcher] = [await Session.open(), await Session.open()];
  try {
    for (let round = 0; round < 10; round++) {
      psql(`drop schema "${schema}" cascade`);
      await holder.run(`begin; create schema "${schema}";`);
      const pair = await bridges(at, 2);
      const answers = Promise.allSettled(pair.map((limiter) => limiter.acquire(ask([{ key: key('setup'), calls: 600, perMs: 60_000 }]))));
      await moduleSessionsWaiting(watcher, { count: 2, withinMs: 10_000 });
      await holder.run('rollback;');
      for (const answer of await answers) {
        if (answer.status === 'rejected') (failed++, errors.add(messageOf(answer.reason)));
        else if (!answer.value.granted) failed++;
      }
      assert.equal(one(`select to_regclass('"${schema}".limits') is not null and to_regclass('"${schema}".throttles') is not null`), 't');
      await closed(pair);
    }
  } finally {
    holder.close();
    watcher.close();
  }
  console.log(`case 7a: ${failed} of 20 setups failed ${[...errors].join('; ')}`);
  assert.equal(failed, 0, `${failed} of 20 setups run two at a time failed: ${[...errors].join('; ')}`);
});

test("case 7b: a setup killed part way leaves no table, and the next setup creates both (psql plays the killed setup, under the module's advisory lock)", { timeout: 60_000 }, async () => {
  const { at, schema } = await limiterProject();
  psql(`drop schema "${schema}" cascade`);
  const victim = await Session.open();
  await victim.run(`begin; select pg_advisory_xact_lock(hashtext('lf-postgres-limiter:${schema}')); create schema "${schema}"; create table "${schema}".limits (key text primary key);`);
  psql(`select pg_terminate_backend(${victim.pid})`);
  victim.close();
  await sleep(200);
  assert.equal(one(`select to_regnamespace('"${schema}"') is null`), 't', 'the killed setup left nothing');
  const limiter = await oneBridge(at);
  assert.ok((await limiter.acquire(ask([{ key: key('after'), calls: 10, perMs: 1_000 }]))).granted);
  assert.equal(one(`select to_regclass('"${schema}".limits') is not null and to_regclass('"${schema}".throttles') is not null`), 't');
});

test("case 7c: a setup beside the Node limiter's tables does not wait for a Node acquire's rows, and waits its turn behind a setup's lock", { timeout: 60_000 }, async () => {
  const { at, schema } = await limiterProject();
  psql(`drop schema "${schema}" cascade;
        create schema "${schema}";
        create table "${schema}".buckets (key text primary key);
        create table "${schema}".calls (bucket text not null, at double precision not null, cost double precision not null);
        create table "${schema}".permits (permit text not null, bucket text not null, lapses_at double precision not null, primary key (permit, bucket));
        create table "${schema}".throttles (key text primary key, until_at double precision not null);
        insert into "${schema}".throttles values ('k', 1);`);
  const node = await Session.open();
  let besideNode: number;
  let behindLock: number;
  let committing: number;
  try {
    await node.run(`begin; insert into "${schema}".buckets (key) values ('b'); delete from "${schema}".throttles where key = 'k' and until_at <= 2;`);
    const first = await oneBridge(at);
    let asked = Date.now();
    assert.ok((await first.acquire(ask([{ key: key('beside'), calls: 10, perMs: 1_000 }]))).granted);
    besideNode = Date.now() - asked;
    await node.run('rollback;');

    psql(`drop table "${schema}".limits`);
    await node.run(`begin; select pg_advisory_xact_lock(hashtext('lf-postgres-limiter:${schema}'));`);
    const second = await oneBridge(at);
    asked = Date.now();
    // Timed when it answers, not when the test reads it after the commit.
    const waiting = second.acquire(ask([{ key: key('behind'), calls: 10, perMs: 1_000 }])).then((answer) => ({ answer, at: Date.now() }));
    await sleep(2_000);
    committing = Date.now();
    await node.run('commit;');
    const { answer, at: answered } = await waiting;
    assert.ok(answer.granted);
    behindLock = answered - asked;
    assert.ok(answered >= committing, `the setup answered ${committing - answered}ms before the lock was let go`);
  } finally {
    node.close();
  }
  console.log(`case 7c: setup beside a Node acquire ${besideNode}ms, behind a setup's lock ${behindLock}ms`);
  // The first call of a bridge also starts the module and connects.
  assert.ok(besideNode < 1_500, `beside a Node acquire: ${besideNode}ms`);
});

// Postgres does not log DDL run inside a `do` block under log_statement=ddl, so an event trigger,
// there only for this case, counts the DDL commands every session runs.
test('case 7d: a fresh setup runs DDL, and a second setup of the same schema runs none', { timeout: 60_000 }, async () => {
  psql(`create table public.lf_test_ddl_seen (tag text not null);
        create function public.lf_test_ddl_seen() returns event_trigger language plpgsql as $$ begin insert into public.lf_test_ddl_seen values (tg_tag); end $$;
        create event trigger lf_test_ddl_seen on ddl_command_start execute function public.lf_test_ddl_seen();`);
  let fresh: number;
  let second: number;
  try {
    const { at } = await limiterProject();
    fresh = Number(one('select count(*) from public.lf_test_ddl_seen'));
    psql('delete from public.lf_test_ddl_seen');
    const limiter = await oneBridge(at);
    assert.ok((await limiter.acquire(ask([{ key: key('second'), calls: 10, perMs: 1_000 }]))).granted);
    second = Number(one('select count(*) from public.lf_test_ddl_seen'));
  } finally {
    psql('drop event trigger if exists lf_test_ddl_seen; drop function if exists public.lf_test_ddl_seen(); drop table if exists public.lf_test_ddl_seen;');
  }
  console.log(`case 7d: first setup ${fresh} DDL commands, second ${second}`);
  assert.ok(fresh > 0, `connect's setup of a fresh schema ran ${fresh} DDL commands`);
  assert.equal(second, 0, `a second setup ran ${second} DDL commands`);
});

/** The pid of the one bridge serving the project at `dir`: a process this file started. */
function bridgePid(dir: string): number {
  const found = spawnSync('pgrep', ['-f', `contract-limiter-slot --dir ${dir}`], { encoding: 'utf8' });
  const pids = found.stdout.split('\n').filter((line) => line !== '');
  assert.equal(pids.length, 1, `one bridge serves ${dir}: ${pids.join(', ')}`);
  return Number(nth(pids, 0));
}

// LIMITER-ATTACK.md finding 4: a worker stopped inside setup must not hold the setup lock for as
// long as it stays stopped. Setup is one statement, so the server ends it without the client.
test("a worker stopped by SIGSTOP inside setup holds up no other worker's setup: the second worker's first call is granted within a few seconds", { timeout: 60_000 }, async () => {
  const { at, schema } = await limiterProject();
  const { at: stoppedAt } = await limiterProject(schema);
  psql(`drop schema "${schema}" cascade`);
  const [holder, watcher] = [await Session.open(), await Session.open()];
  let stopped: number | undefined;
  try {
    await holder.run(`begin; select pg_advisory_xact_lock(hashtext('lf-postgres-limiter:${schema}'));`);
    const first = await oneBridge(stoppedAt);
    const firstAnswer = first.acquire(ask([{ key: key('stopped'), calls: 10, perMs: 1_000 }])).then(
      (answer) => answer,
      (error: unknown) => messageOf(error),
    );
    await moduleSessionsWaiting(watcher, { count: 1, withinMs: 10_000 });
    stopped = bridgePid(stoppedAt.dir);
    process.kill(stopped, 'SIGSTOP');
    await holder.run('commit;');
    const committed = Date.now();
    const second = await oneBridge(at);
    const answer = await second.acquire(ask([{ key: key('second'), calls: 10, perMs: 1_000 }])).then(
      (grant) => JSON.stringify(grant),
      (error: unknown) => messageOf(error),
    );
    const took = Date.now() - committed;
    const idle = one(`select count(*) from pg_stat_activity where application_name = '${APPLICATION}' and datname = current_database() and state = 'idle in transaction'`);
    console.log(`finding 4: the second worker answered ${took}ms after the lock was let go: ${answer}; module sessions idle in a transaction: ${idle}`);
    assert.match(answer, /"granted":true/, answer);
    assert.ok(took < 5_000, `the second worker waited ${took}ms on the stopped one`);
    assert.equal(idle, '0', 'no session of the module sits idle in a transaction');
    process.kill(stopped, 'SIGCONT');
    stopped = undefined;
    await firstAnswer;
  } finally {
    if (stopped !== undefined) process.kill(stopped, 'SIGCONT');
    holder.close();
    watcher.close();
  }
});

// LIMITER-ATTACK.md finding 9: an operator who drops the tables under a running worker.
test('tables dropped under a running worker: the call that meets them fails, and its next call sets them up again and is granted', { timeout: 30_000 }, async () => {
  const { at, schema } = await limiterProject();
  const limiter = await oneBridge(at);
  const request = ask([{ key: key('dropped'), calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  psql(`drop schema "${schema}" cascade`);
  const met = await limiter.acquire(request).then(
    (answer) => `answered ${JSON.stringify(answer)}`,
    (error: unknown) => messageOf(error),
  );
  assert.match(met, /SQLSTATE 42P01/, met);
  const after = await limiter.acquire(request).then(
    (answer) => JSON.stringify(answer),
    (error: unknown) => messageOf(error),
  );
  console.log(`finding 9, dropped: ${met}; then ${after}`);
  assert.match(after, /"granted":true/, after);
  assert.equal(one(`select to_regclass('"${schema}".limits') is not null and to_regclass('"${schema}".throttles') is not null`), 't');
});

const NOT_OURS = (table: string) => new RegExp(`the schema's ${table} is not this module's table: name another schema in the schema setting, or drop that ${table}`);

test("connect on a schema whose limits table has other columns is refused, naming the table, and so is a worker's next call after a column of it is dropped", { timeout: 60_000 }, async () => {
  const schema = freshSchema();
  psql(`create schema "${schema}"; create table "${schema}".limits (key text primary key, n integer); create table "${schema}".throttles (key text primary key, until_at double precision not null);`);
  const foreign = await postgresLimiterProject(URL_GIVEN, { schema, cacheDir: CACHE, connect: false });
  projects.push(foreign);
  const refused = await foreign.run('connect', 'limiter=@lf/postgres', '--yes', '--setting', `url=${URL_GIVEN}`, '--setting', `schema=${schema}`);
  console.log(`finding 9, another shape: connect exit ${refused.code}: ${refused.out.trim()}`);
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, NOT_OURS('limits'));

  const { at, schema: running } = await limiterProject();
  const limiter = await oneBridge(at);
  const request = ask([{ key: key('column'), calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  psql(`alter table "${running}".limits drop column held`);
  const met = await limiter.acquire(request).then(
    (answer) => `answered ${JSON.stringify(answer)}`,
    (error: unknown) => messageOf(error),
  );
  assert.match(met, /SQLSTATE 42703/, met);
  const next = await limiter.acquire(request).then(
    (answer) => `answered ${JSON.stringify(answer)}`,
    (error: unknown) => messageOf(error),
  );
  console.log(`finding 9, a column dropped: ${met}; then ${next}`);
  assert.match(next, NOT_OURS('limits'));
});

// LIMITER-ATTACK.md finding 10: a throttle or a release that meets a row another session holds
// waits for it as long as a statement may run, rather than acquire's 500 ms.
test('a throttle that meets a row held 2 s by another session waits for it and is recorded', { timeout: 30_000 }, async () => {
  const limiter = await oneBridge(main.at);
  const throttled = key('held-throttle');
  await limiter.throttle({ key: throttled, until: new Date(Date.now() + 1_000).toISOString() });
  const holder = await Session.open();
  try {
    await holder.run(`begin; select 1 from "${main.schema}".throttles where key = '${throttled}' for update;`);
    const letGo = sleep(2_000).then(() => holder.run('commit;'));
    const asked = Date.now();
    const [recorded] = await Promise.all([
      limiter.throttle({ key: throttled, until: new Date(Date.now() + 60_000).toISOString() }).then(
        () => 'recorded',
        (error: unknown) => messageOf(error),
      ),
      letGo,
    ]);
    console.log(`finding 10: throttle ${recorded} after ${Date.now() - asked}ms`);
    assert.equal(recorded, 'recorded');
  } finally {
    holder.close();
  }
  const heldFor = Number(one(`select until_at - extract(epoch from clock_timestamp()) * 1000 from "${main.schema}".throttles where key = '${throttled}'`));
  assert.ok(heldFor > 50_000, `the throttle was recorded: held for ${heldFor} ms more`);
  // The longer wait was the throttle statement's own: the connection's acquires still wait 500 ms.
  await aHeldRowIsRefusedWithinASecond(limiter, main.schema);
});

test('a release that meets a row held 2 s by another session waits for it and lands', { timeout: 30_000 }, async () => {
  const limiter = await oneBridge(main.at);
  const place = key('held-release');
  const grant = await limiter.acquire(ask([{ key: place, concurrent: 2 }]));
  assert.ok(grant.granted);
  const holder = await Session.open();
  try {
    await holder.run(`begin; select 1 from "${main.schema}".limits where key = '${place}' for update;`);
    const letGo = sleep(2_000).then(() => holder.run('commit;'));
    const [released] = await Promise.all([
      limiter.release(grant.permit).then(
        () => 'released',
        (error: unknown) => messageOf(error),
      ),
      letGo,
    ]);
    console.log(`finding 10: release ${released}`);
    assert.equal(released, 'released');
  } finally {
    holder.close();
  }
  assert.equal(one(`select held ? '${grant.permit}' from "${main.schema}".limits where key = '${place}'`), 'f', 'the permit was let go');
});

test('case 5: a throttle committed while acquires queue behind a held row is seen by every one of them', { timeout: 60_000 }, async () => {
  const limiters = await bridges(main.at, CALLERS + 1);
  const throttler = nth(limiters, CALLERS);
  for (const before of ['throttled before', 'never throttled']) {
    const limit = { key: key('search'), calls: 600, perMs: 60_000 };
    const caller = key('k');
    assert.ok((await throttler.acquire(ask([limit], before === 'throttled before' ? {} : { key: key('other') }))).granted);
    if (before === 'throttled before') await throttler.throttle({ key: caller, until: new Date(Date.now() - 1_000).toISOString() });
    const [holder, watcher] = [await Session.open(), await Session.open()];
    let answers: LimitGrant[];
    let until: number;
    try {
      await holder.run(`begin; select 1 from "${main.schema}".limits where key = '${limit.key}' for update;`);
      const queued = limiters.slice(0, CALLERS).map((limiter) => limiter.acquire(ask([limit], { key: caller })));
      // Each gives up at the lock timeout, so the throttle and the commit come before that.
      await moduleSessionsWaiting(watcher, { count: CALLERS, withinMs: 400 });
      until = Date.now() + 60_000;
      await throttler.throttle({ key: caller, until: new Date(until).toISOString() });
      await holder.run('commit;');
      answers = await Promise.all(queued);
    } finally {
      holder.close();
      watcher.close();
    }
    console.log(`case 5 (${before}): ${answers.map((answer) => (answer.granted ? 'granted' : `${Date.parse(answer.retryAt) - until}ms past the throttle`)).join(', ')}`);
    assert.equal(throttleBreach(answers, until), undefined, before);
  }
});

// An acquire waits for a row only while another statement locks it, for milliseconds; one that
// waited out the lock timeout met rows locked in the opposite order, which the module's fixed order
// prevents (the lock timeout turns that deadlock into two refusals, not an error).
test('case 6: 10,000 acquires, releases and throttles from callers at once, on two shared limits and 50 throttled keys, end in no error, and no acquire waits out the lock timeout', { timeout: 300_000 }, async () => {
  const limiters = await bridges(main.at, CALLERS);
  const first = nth(limiters, 0);
  const [a, b] = [{ key: key('a'), calls: 100_000, perMs: 60_000, concurrent: 30 }, { key: key('b'), calls: 50_000, perMs: 60_000, concurrent: 10 }];
  const throttled = Array.from({ length: 50 }, (_, i) => key(`t${i}`));
  for (const [i, keyed] of throttled.entries()) await first.throttle({ key: keyed, until: new Date(Date.now() - 1_000 - i).toISOString() });
  const pick = <T>(xs: readonly T[]): T => nth(xs, Math.floor(Math.random() * xs.length));
  const counts = { acquire: 0, granted: 0, release: 0, throttle: 0, errors: 0, pastLockTimeout: 0, longestAcquire: 0 };
  const permits: string[] = [];
  const errors = new Set<string>();
  let left = 10_000;
  await Promise.all(
    limiters.map(async (limiter) => {
      while (left-- > 0) {
        const r = Math.random();
        try {
          if (r < 0.6) {
            counts.acquire++;
            const asked = Date.now();
            const answer = await limiter.acquire(ask(Math.random() < 0.5 ? [a, b] : [b, a], { key: pick(throttled), holdMs: 2_000 }));
            const took = Date.now() - asked;
            counts.longestAcquire = Math.max(counts.longestAcquire, took);
            // A wait that ran out the lock timeout ends in a refusal; a slow call that was granted waited for no row.
            if (!answer.granted && took >= LOCK_TIMEOUT_MS) counts.pastLockTimeout++;
            if (answer.granted) (counts.granted++, permits.push(answer.permit));
          } else if (r < 0.85) {
            counts.release++;
            const permit = permits.splice(Math.floor(Math.random() * permits.length), 1)[0];
            if (permit !== undefined) await limiter.release(permit);
          } else {
            counts.throttle++;
            await limiter.throttle({ key: pick(throttled), until: new Date(Date.now() + Math.random() * 400 - 200).toISOString() });
          }
        } catch (error) {
          counts.errors++;
          errors.add(messageOf(error));
        }
      }
    }),
  );
  console.log(`case 6: ${JSON.stringify(counts)}`);
  assert.equal(counts.errors, 0, [...errors].join('; '));
  assert.equal(counts.pastLockTimeout, 0, `${counts.pastLockTimeout} acquires waited out the lock timeout, the longest ${counts.longestAcquire}ms`);
});

test('case 8: two releases declaring "90 per 6 s" apart, one with burst 84, pass no more than 85 in any 6 s', { timeout: 60_000 }, async () => {
  const limiters = await bridges(main.at, CALLERS);
  const shared = key('x');
  const plain = { key: shared, calls: 90, perMs: 6_000 };
  const burst = { ...plain, burst: 84 };
  assert.ok((await nth(limiters, 0).acquire(ask([burst]))).granted);
  // The burst release's bucket full, as after 400 idle seconds.
  psql(`update "${main.schema}".limits set at = at - 400000, tokens = 0 where key = '${shared}'`);
  const grants = await greedy(limiters, {
    request: (i) => ask([i % 2 === 0 ? burst : plain]),
    end: Date.now() + 18_000,
    startAfter: (i) => (i % 2 === 0 ? 0 : 300),
  });
  console.log(`case 8: ${grants.length} grants in 18 s, at most ${mostInWindow(grants, 6_000)} in any 6 s`);
  assert.equal(windowBreach(grants, { perMs: 6_000, most: 85 }), undefined);
});

test('case 1: callers retrying at once on "10 per 2 s" pass at most 9 in any 2 s, and their total is within one of the bucket plus the refill', { timeout: 90_000 }, async () => {
  const limiters = await bridges(main.at, CALLERS);
  const rate = { key: key('search'), calls: 10, perMs: 2_000 };
  const grants = await greedy(limiters, { request: () => ask([rate]), end: Date.now() + 30_000 });
  const { bucket, refill } = bucketOf(rate);
  console.log(`case 1: ${grants.length} grants in 30 s, at most ${mostInWindow(grants, rate.perMs)} in any 2 s; ${totalBreach(grants, { bucket, refill, perMs: rate.perMs }) ?? 'total within one of the bucket plus the refill'}`);
  assert.equal(windowBreach(grants, { perMs: rate.perMs, most: 9 }), undefined);
  assert.equal(totalBreach(grants, { bucket, refill, perMs: rate.perMs }), undefined);
});

test('after a hold on "900 a minute" ends, eight callers at once resume at the steady rate: one token at its end, refilled from then', { timeout: 60_000 }, async () => {
  const limiters = await bridges(main.at, CALLERS);
  const first = nth(limiters, 0);
  const rate = { key: key('after-hold'), calls: 900, perMs: 60_000 };
  const caller = key('held');
  // One call leaves 212.75 tokens: without the rule the hold's end would pass the bucket at once.
  assert.ok((await first.acquire(ask([rate], { key: caller }))).granted);
  const until = Date.now() + 3_000;
  await first.throttle({ key: caller, until: new Date(until).toISOString() });
  const grants = await greedy(limiters, { request: () => ask([rate], { key: caller }), end: until + 5_000 });
  const { ratePerMs } = bucketOf(rate);
  const within = (ms: number) => grants.filter((grant) => grant.after < until + ms).length;
  // 1 + 10.6875 a second: 11 in the first second, 54 in five. The database's clock may differ from
  // this one by a few milliseconds, so one more is allowed.
  const [rule1, rule5] = [Math.floor(1 + ratePerMs * 1_000), Math.floor(1 + ratePerMs * 5_000)];
  console.log(`after a hold: ${within(0)} before its end; ${within(1_000)} in the first second (the rule: ${rule1}); ${within(5_000)} in five (the rule: ${rule5}); without the rule the first second passes 213`);
  assert.equal(within(0), 0, 'a grant before the hold ended');
  assert.ok(within(1_000) <= rule1 + 1, `${within(1_000)} in the first second after the hold, where the rule allows ${rule1}`);
  assert.ok(within(5_000) <= rule5 + 1, `${within(5_000)} in the first five seconds after the hold, where the rule allows ${rule5}`);
  assert.ok(within(5_000) >= rule5 - 3, `${within(5_000)} in the first five seconds after the hold: the steady rate did not resume`);
});

test('a shared bucket: after A\'s hold ends and B is granted once, eight callers as A resume at one token and the refill, not the bucket', { timeout: 60_000 }, async () => {
  const limiters = await bridges(main.at, CALLERS);
  const first = nth(limiters, 0);
  const shared = { key: key('shared'), calls: 900, perMs: 60_000 };
  const [held, other] = [key('held'), key('other')];
  // One call leaves 212.75 tokens; the bucket is full again by the hold's end.
  assert.ok((await first.acquire(ask([shared], { key: held }))).granted);
  const until = Date.now() + 3_000;
  await first.throttle({ key: held, until: new Date(until).toISOString() });
  await sleep(until + 20 - Date.now());
  assert.ok((await first.acquire(ask([shared], { key: other }))).granted, "B's one grant after A's hold ended");
  const grants = await greedy(limiters, { request: () => ask([shared], { key: held }), end: until + 3_000 });
  const { ratePerMs } = bucketOf(shared);
  const within = (ms: number) => grants.filter((grant) => grant.after < until + ms).length;
  const [rule1, rule3] = [Math.floor(1 + ratePerMs * 1_000), Math.floor(1 + ratePerMs * 3_000)];
  console.log(`shared bucket: ${within(0)} before the hold's end; ${within(1_000)} in the first second (the rule: ${rule1}); ${within(3_000)} in three (the rule: ${rule3}); without the rule A takes the bucket, 212, at once`);
  assert.equal(within(0), 0, 'a grant before the hold ended');
  assert.ok(within(1_000) <= rule1 + 1, `${within(1_000)} in the first second after the hold, where the rule allows ${rule1}`);
  assert.ok(within(3_000) <= rule3 + 1, `${within(3_000)} in the first three seconds after the hold, where the rule allows ${rule3}`);
  assert.ok(within(3_000) >= rule3 - 3, `${within(3_000)} in the first three seconds after the hold: the steady rate did not resume`);
});

test('case 2: callers naming two limits in shuffled order, one short, meet no deadlock, and the short row spent a token for each grant', { timeout: 60_000 }, async () => {
  const limiters = await bridges(main.at, CALLERS);
  const wide = { key: key('wide'), calls: 600, perMs: 60_000 };
  const short = { key: key('short'), calls: 10, perMs: 2_000 };
  assert.ok((await nth(limiters, 0).acquire(ask([wide, short]))).granted);
  const [shortBefore, wideBefore] = [row(main.schema, short.key), row(main.schema, wide.key)];
  const grants = await greedy(limiters, { request: () => ask(Math.random() < 0.5 ? [wide, short] : [short, wide]), end: Date.now() + 20_000 });
  const [shortAfter, wideAfter] = [row(main.schema, short.key), row(main.schema, wide.key)];
  console.log(`case 2: ${grants.length} grants in 20 s, at most ${mostInWindow(grants, short.perMs)} in any 2 s; the short row spent ${shortBefore.tokens + bucketOf(short).ratePerMs * (shortAfter.at - shortBefore.at) - shortAfter.tokens} tokens`);
  assert.equal(windowBreach(grants, { perMs: short.perMs, most: 9 }), undefined);
  assert.equal(replayBreach({ before: shortBefore, after: shortAfter, ratePerMs: bucketOf(short).ratePerMs, grants: grants.length }), undefined);
  // The wide bucket fills between grants and loses what spills: it spent no more than it refilled.
  const wideSpent = wideBefore.tokens + bucketOf(wide).ratePerMs * (wideAfter.at - wideBefore.at) - wideAfter.tokens;
  assert.ok(wideSpent >= grants.length - 1e-6, `the wide row spent ${wideSpent} tokens over ${grants.length} grants`);
});

for (const contractCase of limiterContractCases) {
  test(`the contract: ${contractCase.name}`, { timeout: contractCase.timeoutMs ?? 30_000 }, async () => {
    const limiter = bridge(main.at);
    try {
      await limiter.open();
      await contractCase.run(limiter);
    } finally {
      await limiter.close();
    }
  });
}

test('a second bridge on the same database shares the count, and opening again changes nothing', { timeout: 30_000 }, async () => {
  const pair = await bridges(main.at, 2);
  const [first, second] = [nth(pair, 0), nth(pair, 1)];
  await first.open();
  const place = { key: key('shared'), concurrent: 2 };
  assert.ok((await first.acquire(ask([place]))).granted);
  assert.ok((await second.acquire(ask([place]))).granted);
  assert.ok(!(await first.acquire(ask([place]))).granted, 'both processes counted');
  const throttled = key('throttled');
  await second.throttle({ key: throttled, until: new Date(Date.now() + 60_000).toISOString() });
  assert.ok(!(await first.acquire(ask([], { key: throttled }))).granted, 'a throttle one process reports holds on the other');
});

test('40 acquires across two processes at once grant exactly 5 of a limit of 5 at once', { timeout: 30_000 }, async () => {
  const pair = await bridges(main.at, 2);
  const place = { key: key('race'), concurrent: 5 };
  const answers = await Promise.all(Array.from({ length: 40 }, (_, i) => nth(pair, i % 2).acquire(ask([place]))));
  assert.equal(answers.filter((answer) => answer.granted).length, 5);
});

test('the connection is kept: 20 acquires and releases through one bridge use one, opened before the second acquire; stopping the bridge closes it within 2 s', { timeout: 60_000 }, async () => {
  // Only this bridge's connections are counted: the others of the file are stopped first.
  await closed(opened.splice(0));
  for (const stopped = Date.now(); moduleSessions() > 0 && Date.now() - stopped < 5_000; ) await sleep(100);
  assert.equal(moduleSessions(), 0, 'no other bridge is connected');
  const limiter = bridge(main.at);
  await limiter.open();
  const place = { key: key('kept'), calls: 600, perMs: 60_000, concurrent: 3 };
  const first = await limiter.acquire(ask([place]));
  assert.ok(first.granted);
  await limiter.release(first.permit);
  const afterFirst = Number(one('select extract(epoch from clock_timestamp()) * 1000'));
  for (let i = 1; i < 20; i++) {
    const grant = await limiter.acquire(ask([place]));
    assert.ok(grant.granted);
    await limiter.release(grant.permit);
  }
  const [count, oldest] = psql(`select count(*), extract(epoch from min(backend_start)) * 1000 from pg_stat_activity where application_name = '${APPLICATION}' and datname = current_database()`)[0] ?? [];
  console.log(`kept: ${count} connections after 20 acquires and releases`);
  assert.equal(Number(count), 1, `${count} connections`);
  assert.ok(Number(oldest) < afterFirst, 'the connection was opened before the second acquire');
  await limiter.close();
  let left = moduleSessions();
  for (const stopped = Date.now(); left > 0 && Date.now() - stopped < 2_000; left = moduleSessions()) await sleep(100);
  assert.equal(left, 0, 'the connections of a stopped bridge are closed within 2 s');
});

// The module takes the database's host and port out of what it answers (its settings hold the
// password beside them), so the refusal says "the database's address", not 127.0.0.1:1.
// LIMITER-ATTACK.md finding 11: a setting left out of a second connect is kept, and one given
// empty is cleared. The rule is connect's, for every role module (docs/contracts/role-modules.md).
test('connect again without the schema setting keeps it, and --setting schema= clears it', { timeout: 60_000 }, async () => {
  const { at, schema } = await limiterProject();
  const secrets = join(at.dir, '.lf/secrets.yaml');
  const schemaKept = () => readFileSync(secrets, 'utf8').includes(schema);
  assert.ok(schemaKept(), 'the first connect wrote the schema');
  const again = await at.run('connect', 'limiter=@lf/postgres', '--yes', '--setting', `url=${URL_GIVEN}`);
  assert.equal(again.code, 0, again.out);
  assert.ok(schemaKept(), `connect without the schema setting kept it: ${again.out.trim()}`);
  const cleared = await at.run('connect', 'limiter=@lf/postgres', '--yes', '--setting', 'schema=');
  assert.equal(cleared.code, 0, cleared.out);
  assert.ok(!schemaKept(), `--setting schema= cleared it: ${cleared.out.trim()}`);
  assert.ok(readFileSync(secrets, 'utf8').includes('127.0.0.1'), 'the url was kept');
});

test("connect with a url naming an address nothing listens on fails as the database's address refused, and shows neither the address nor the password, and writes no secrets entry", { timeout: 60_000 }, async () => {
  const at = await postgresLimiterProject(URL_GIVEN, { schema: freshSchema(), cacheDir: CACHE, connect: false });
  projects.push(at);
  const refused = await at.run('connect', 'limiter=@lf/postgres', '--yes', '--setting', 'url=postgres://postgres:lf-test@127.0.0.1:1/postgres?sslmode=disable');
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /limiter=@lf\/postgres: limiter\.open: the database: the database's address: Connection refused/, refused.out);
  assert.ok(!refused.out.includes('127.0.0.1'), `the address is shown: ${refused.out}`);
  assert.ok(!refused.out.includes('lf-test'), 'the password is not shown');
  const secrets = join(at.dir, '.lf/secrets.yaml');
  assert.ok(!existsSync(secrets) || !readFileSync(secrets, 'utf8').includes('limiter_postgres'), 'no secrets entry');
});

test('connect with a url that has no sslmode is refused by a server without TLS, as verify-full is, and sends no password in plain text', { timeout: 60_000 }, async () => {
  const at = await postgresLimiterProject(URL_GIVEN, { schema: freshSchema(), cacheDir: CACHE, connect: false });
  projects.push(at);
  for (const mode of ['', '?sslmode=verify-full']) {
    const refused = await at.run('connect', 'limiter=@lf/postgres', '--yes', '--setting', `url=${URL_GIVEN.replace('?sslmode=disable', mode)}`);
    assert.notEqual(refused.code, 0, refused.out);
    assert.match(refused.out, /limiter\.open: the database: the server does not offer TLS, and the url setting needs it: only sslmode=disable sends plain text/, `${mode}: ${refused.out}`);
  }
  assert.equal(moduleSessionPids().length, 0, 'no session was opened');
});

const TLS_URL = process.env.LF_TEST_POSTGRES_TLS_URL;
const TLS_ROOTS = process.env.LF_TEST_POSTGRES_TLS_ROOTS;
const NO_TLS = TLS_URL === undefined || TLS_ROOTS === undefined ? 'LF_TEST_POSTGRES_TLS_URL and LF_TEST_POSTGRES_TLS_ROOTS are not set' : undefined;
if (NO_TLS !== undefined) console.log(`skipped, the TLS case: ${NO_TLS}`);

test("over TLS with sslmode=verify-full and lf_tls_roots: the contract's first case passes, and the module's connections use TLS", { skip: NO_TLS, timeout: 60_000 }, async () => {
  assert.ok(TLS_URL !== undefined && TLS_ROOTS !== undefined);
  const at = await postgresLimiterProject(TLS_URL, { schema: freshSchema(), cacheDir: CACHE, tlsRoots: resolve(TLS_ROOTS) });
  projects.push(at);
  const limiter = bridge(at);
  opened.push(limiter);
  await limiter.open();
  await nth(limiterContractCases, 0).run(limiter);
  // psql reads the server without the module's roots: encrypted, the certificate not checked.
  const tls = psql(`select s.ssl from pg_stat_ssl s join pg_stat_activity a using (pid) where a.application_name = '${APPLICATION}'`, TLS_URL.replace('sslmode=verify-full', 'sslmode=require'));
  assert.ok(tls.length > 0 && tls.every(([ssl]) => ssl === 't'), JSON.stringify(tls));
});
