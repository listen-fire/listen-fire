// limiter=@lf/postgres (role-modules/limiter-postgres), the built WebAssembly module, against a
// real Postgres: every call goes through listen-fire's limiter bridge (`--contract-limiter-slot`)
// over a project that installed and connected the module, never to the statements directly. psql
// is used only to see the rows, hold a row or a lock, and end a session, as the trial did.
//
// The database is `LF_TEST_POSTGRES_URL`, a throwaway Postgres 16 with nothing else in it; there is
// no default. `LF_TEST_POSTGRES_CONTAINER` names its Docker container, for the cases that read its
// log (started with `-c log_statement=ddl`) or restart it; without it they are skipped.
//
// One bridge is one listen-fire process, which asks its module one call at a time; callers at once
// are several bridges, each with its own instance of the module and its own pool of connections.
// The bounds are the trial's (plans' DESIGN-token-bucket-3.md, section 3), checked by
// limiter_bounds.ts, whose own tests show each check failing on its bound.

import assert from 'node:assert/strict';
import { spawn, spawnSync, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, before, test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { limiterContractCases } from 'movement-engine/services/limiter/contract';
import type { LimitGrant, LimitRequest } from 'movement-engine/services/limiter/limiter';
import { RpcLimiter } from 'movement-engine/services/limiter/rpc_limiter';

import { lfBinary } from '../lf_bin';
import { mostInWindow, replayBreach, throttleBreach, totalBreach, windowBreach, type Seen } from '../limiter_bounds';
import { postgresLimiterProject, type RoleModuleProject } from '../role_module';

const given = process.env.LF_TEST_POSTGRES_URL;
if (given === undefined || given === '') throw new Error('LF_TEST_POSTGRES_URL is not set: these tests run only against a throwaway Postgres named by it');
const URL: string = given;
const CONTAINER = process.env.LF_TEST_POSTGRES_CONTAINER;
const NO_CONTAINER = CONTAINER === undefined || CONTAINER === '' ? 'LF_TEST_POSTGRES_CONTAINER is not set: this case reads the server log or restarts the server' : undefined;

const APPLICATION = 'listen-fire limiter=@lf/postgres';
/** Bridges asking at once: the most connections one instance keeps. */
const CALLERS = 8;
const HOLD_MS = 60_000;

/** One compiled module for every project of the file. */
const CACHE = mkdtempSync(join(tmpdir(), 'lf-limiter-pg-cache-'));
process.env.LF_CACHE_DIR = CACHE;

/** One statement's rows, tab separated, through psql. */
function psql(sql: string, url = URL): string[][] {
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

/** A psql session kept open: a transaction it begins holds its locks until it commits. */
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
    const child = spawn('psql', [URL, '-X', '-q', '-A', '-t', '-v', 'ON_ERROR_STOP=0']);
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

  /** What `sql` printed, once psql has run it. */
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

/** A bridge to the project's limiter: one listen-fire process, the module's own instance. */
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

async function closed(limiters: readonly RpcLimiter[]): Promise<void> {
  await Promise.all(limiters.map((limiter) => limiter.close()));
}

const projects: RoleModuleProject[] = [];

function freshSchema(): string {
  return `lf_limiter_test_${randomUUID().replace(/-/g, '').slice(0, 12)}`;
}

async function limiterProject(schema = freshSchema()): Promise<{ at: RoleModuleProject; schema: string }> {
  const at = await postgresLimiterProject(URL, { schema, cacheDir: CACHE });
  projects.push(at);
  return { at, schema };
}

function key(name: string): string {
  return `${name}:${randomUUID()}`;
}

function ask(limits: LimitRequest['limits'], extra: Partial<LimitRequest> = {}): LimitRequest {
  return { key: key('caller'), cost: 1, limits, holdMs: HOLD_MS, ...extra };
}

/** The module's live sessions on the database. */
function moduleSessions(): number {
  return Number(one(`select count(*) from pg_stat_activity where application_name = '${APPLICATION}'`));
}

function serverLog(): string[] {
  assert.ok(CONTAINER !== undefined);
  const logs = spawnSync('docker', ['logs', CONTAINER], { encoding: 'utf8', maxBuffer: 1 << 28 });
  return `${logs.stdout}${logs.stderr}`.split('\n');
}

/** A row's tokens and instant. */
function row(schema: string, limit: string): { tokens: number; at: number } {
  const [tokens, at] = psql(`select tokens, at from "${schema}".limits where key = '${limit}'`)[0] ?? [];
  return { tokens: Number(tokens), at: Number(at) };
}

/** Callers asking `request()` as fast as they may until `end` (the caller's clock), each waiting
 *  for the instant a refusal names, as listen-fire's own callers do. */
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
let mainDdlLines = 0;

before(async () => {
  const lines = NO_CONTAINER === undefined ? serverLog().length : 0;
  main = await limiterProject();
  if (NO_CONTAINER === undefined) mainDdlLines = serverLog().slice(lines - 1).filter((line) => line.includes('statement:') && line.includes(main.schema)).length;
});

after(async () => {
  await closed(opened);
  await Promise.all(projects.map((project) => project.close()));
  for (const schema of psql(`select nspname from pg_namespace where nspname like 'lf_limiter_test_%'`)) psql(`drop schema if exists "${schema[0]}" cascade`);
});

// ── 1. A fresh setup through connect ─────────────────────────────────────────

test('connect sets a fresh schema up: Postgres 16 takes the setup statements as the module sends them', () => {
  assert.equal(one(`select to_regclass('"${main.schema}".limits') is not null and to_regclass('"${main.schema}".throttles') is not null`), 't');
  assert.equal(moduleSessions(), 0, 'connect let its connections go when it was done');
});

// ── 2. One acquire, one release, one throttle ────────────────────────────────

test('one acquire, one release and one throttle: typed arrays with nulls and the JSON operators reach the rows', async () => {
  const [limiter] = await bridges(main.at, 1);
  assert.ok(limiter !== undefined);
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
  assert.equal(Number(one(`select until_at from "${main.schema}".throttles where key = '${throttled}'`)), Date.parse(until));
  const refused = await limiter.acquire(ask([], { key: throttled }));
  assert.ok(!refused.granted && Date.parse(refused.retryAt) >= Date.parse(until), JSON.stringify(refused));
});

// ── 3. The lock timeout each connection sets, before and after a restart ─────

/** A row held by psql: the module's acquire on it is refused within about a second, never an
 *  error, and its connection serves the next call once the row is free. */
async function aHeldRowIsRefusedWithinASecond(limiter: RpcLimiter): Promise<void> {
  const held = key('held');
  const request = ask([{ key: held, calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  const sessions = moduleSessions();
  const holder = await Session.open();
  try {
    await holder.run(`begin; select 1 from "${main.schema}".limits where key = '${held}' for update;`);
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
  assert.equal(moduleSessions(), sessions, 'on the connections it had');
}

test("a row another session holds makes an acquire a refusal within about a second, and the module's connection serves the next call", async () => {
  const [limiter] = await bridges(main.at, 1);
  assert.ok(limiter !== undefined);
  await aHeldRowIsRefusedWithinASecond(limiter);
});

test('after the database restarts, an acquire on the connection it closed fails as the database, the next is granted on a new connection, which holds the lock timeout too', { skip: NO_CONTAINER }, async () => {
  assert.ok(CONTAINER !== undefined);
  const [limiter] = await bridges(main.at, 1);
  assert.ok(limiter !== undefined);
  const request = ask([{ key: key('restart'), calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  const restarted = spawnSync('docker', ['restart', CONTAINER], { encoding: 'utf8' });
  assert.equal(restarted.status, 0, restarted.stderr);
  await assert.rejects(limiter.acquire(request), (error: unknown) => {
    assert.match(String(Reflect.get(Object(error), 'message')), /the database: /);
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
  await aHeldRowIsRefusedWithinASecond(limiter);
});

// ── 4. The trial's cases ─────────────────────────────────────────────────────

test('case 4: a row held 6 s costs each acquire on it a refusal within twice the lock timeout, the other limit is served, and no session is left waiting', async () => {
  const limiters = await bridges(main.at, CALLERS + 1);
  const [held, free] = [{ key: key('held'), calls: 600, perMs: 60_000 }, { key: key('free'), calls: 10, perMs: 1_000 }];
  assert.ok((await limiters[0]!.acquire(ask([held]))).granted && (await limiters[0]!.acquire(ask([free]))).granted);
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
    await Promise.all([...limiters.slice(0, CALLERS).map(heldCaller), freeCaller(limiters[CALLERS]!)]);
    await holder.run('commit;');
    await sleep(300);
    waitingAfter = Number(one(`select count(*) from pg_stat_activity where application_name = '${APPLICATION}' and wait_event_type = 'Lock'`));
  } finally {
    holder.close();
  }
  console.log(`case 4: ${JSON.stringify({ onHeld, onFree, waitingAfter })}`);
  assert.equal(onHeld.errors, 0, 'every acquire on the held row was refused, none granted or failed');
  assert.ok(onHeld.answers > 0);
  assert.ok(onHeld.longest <= 2 * 500 + 300, `an acquire on the held row took ${onHeld.longest}ms (bound 1,100 ms and 200 ms for the bridge)`);
  assert.ok(onFree.errors === 0 && onFree.grants > 0 && onFree.longest <= 1_000, `the other limit: ${JSON.stringify(onFree)}`);
  assert.equal(waitingAfter, 0, 'no session of the module waits on a lock after the commit');
});

test('a statement cancelled while it runs (57014) fails its call, and the connection serves the next call', async () => {
  const [limiter] = await bridges(main.at, 1);
  assert.ok(limiter !== undefined);
  const held = key('cancelled');
  const request = ask([{ key: held, calls: 600, perMs: 60_000 }]);
  assert.ok((await limiter.acquire(request)).granted);
  const sessions = moduleSessions();
  const holder = await Session.open();
  const canceller = await Session.open();
  try {
    await holder.run(`begin; select 1 from "${main.schema}".limits where key = '${held}' for update;`);
    const acquiring = limiter.acquire(request).then(
      () => 'answered',
      (error: unknown) => String(Reflect.get(Object(error), 'message')),
    );
    let cancelled = '0';
    for (const started = Date.now(); cancelled === '0' && Date.now() - started < 400; ) {
      cancelled = await canceller.run(`select count(pg_cancel_backend(pid)) from pg_stat_activity where application_name = '${APPLICATION}' and wait_event_type = 'Lock';`);
    }
    assert.equal(cancelled, '1', 'the acquire was seen waiting, and cancelled');
    assert.match(await acquiring, /: the database refused a statement: the statement ran past this module's 10 s limit, or was cancelled \(SQLSTATE 57014\)$/);
    await holder.run('commit;');
  } finally {
    holder.close();
    canceller.close();
  }
  assert.ok((await limiter.acquire(request)).granted, 'the connection serves the next call');
  assert.equal(moduleSessions(), sessions, 'on the connection it had');
});

test('case 7a: two setups at once on a fresh schema, ten times, all succeed', async () => {
  const { at, schema } = await limiterProject();
  let failed = 0;
  for (let round = 0; round < 10; round++) {
    psql(`drop schema "${schema}" cascade`);
    const pair = await bridges(at, 2);
    const answers = await Promise.allSettled(pair.map((limiter) => limiter.acquire(ask([{ key: key('setup'), calls: 600, perMs: 60_000 }]))));
    failed += answers.filter((answer) => answer.status === 'rejected' || !answer.value.granted).length;
    assert.equal(one(`select to_regclass('"${schema}".limits') is not null and to_regclass('"${schema}".throttles') is not null`), 't');
    await closed(pair);
  }
  assert.equal(failed, 0, `${failed} of 20 setups run two at a time failed`);
});

test('case 7b: a setup killed part way leaves no table, and the next setup creates both', async () => {
  const { at, schema } = await limiterProject();
  psql(`drop schema "${schema}" cascade`);
  const victim = await Session.open();
  await victim.run(`begin; select pg_advisory_xact_lock(hashtext('lf-postgres-limiter:${schema}')); create schema "${schema}"; create table "${schema}".limits (key text primary key);`);
  psql(`select pg_terminate_backend(${victim.pid})`);
  victim.close();
  await sleep(200);
  assert.equal(one(`select to_regnamespace('"${schema}"') is null`), 't', 'the killed setup left nothing');
  const [limiter] = await bridges(at, 1);
  assert.ok((await limiter!.acquire(ask([{ key: key('after'), calls: 10, perMs: 1_000 }]))).granted);
  assert.equal(one(`select to_regclass('"${schema}".limits') is not null and to_regclass('"${schema}".throttles') is not null`), 't');
});

test("case 7c: a setup beside the Node limiter's tables does not wait for a Node acquire's rows, and waits its turn behind a setup's lock", async () => {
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
  try {
    await node.run(`begin; insert into "${schema}".buckets (key) values ('b'); delete from "${schema}".throttles where key = 'k' and until_at <= 2;`);
    const [first] = await bridges(at, 1);
    let asked = Date.now();
    assert.ok((await first!.acquire(ask([{ key: key('beside'), calls: 10, perMs: 1_000 }]))).granted);
    besideNode = Date.now() - asked;
    await node.run('rollback;');

    psql(`drop table "${schema}".limits`);
    await node.run(`begin; select pg_advisory_xact_lock(hashtext('lf-postgres-limiter:${schema}'));`);
    const [second] = await bridges(at, 1);
    asked = Date.now();
    const waiting = second!.acquire(ask([{ key: key('behind'), calls: 10, perMs: 1_000 }]));
    await sleep(2_000);
    await node.run('commit;');
    assert.ok((await waiting).granted);
    behindLock = Date.now() - asked;
  } finally {
    node.close();
  }
  console.log(`case 7c: setup beside a Node acquire ${besideNode}ms, behind a setup's lock ${behindLock}ms`);
  // The first call of a bridge also starts the module and connects.
  assert.ok(besideNode < 1_500, `beside a Node acquire: ${besideNode}ms`);
  assert.ok(behindLock >= 1_900, `behind the lock: ${behindLock}ms, so it did not wait its turn`);
});

test('case 7d: a fresh setup logs DDL, and a second setup of the same schema logs none', { skip: NO_CONTAINER }, async () => {
  assert.ok(mainDdlLines > 0, `connect's setup of a fresh schema logged ${mainDdlLines} DDL statements`);
  const lines = serverLog().length;
  const [limiter] = await bridges(main.at, 1);
  assert.ok((await limiter!.acquire(ask([{ key: key('second'), calls: 10, perMs: 1_000 }]))).granted);
  const second = serverLog()
    .slice(lines - 1)
    .filter((line) => line.includes('statement:') && line.includes(main.schema)).length;
  console.log(`case 7d: first setup ${mainDdlLines} DDL lines, second ${second}`);
  assert.equal(second, 0, `a second setup logged ${second} DDL statements`);
});

test('case 5: a throttle committed while acquires queue behind a held row is seen by every one of them', async () => {
  const limiters = await bridges(main.at, CALLERS + 1);
  const throttler = limiters[CALLERS]!;
  for (const before of ['throttled before', 'never throttled']) {
    const limit = { key: key('search'), calls: 600, perMs: 60_000 };
    const caller = key('k');
    assert.ok((await throttler.acquire(ask([limit], before === 'throttled before' ? {} : { key: key('other') }))).granted);
    if (before === 'throttled before') await throttler.throttle({ key: caller, until: new Date(Date.now() - 1_000).toISOString() });
    const holder = await Session.open();
    let answers: LimitGrant[];
    let until: number;
    try {
      await holder.run(`begin; select 1 from "${main.schema}".limits where key = '${limit.key}' for update;`);
      const queued = limiters.slice(0, CALLERS).map((limiter) => limiter.acquire(ask([limit], { key: caller })));
      // Every acquire waits on the row; each gives up at 500 ms, so the throttle and the commit come first.
      await sleep(150);
      until = Date.now() + 60_000;
      await throttler.throttle({ key: caller, until: new Date(until).toISOString() });
      await holder.run('commit;');
      answers = await Promise.all(queued);
    } finally {
      holder.close();
    }
    console.log(`case 5 (${before}): ${answers.map((answer) => (answer.granted ? 'granted' : `${Date.parse(answer.retryAt) - until}ms past the throttle`)).join(', ')}`);
    assert.equal(throttleBreach(answers, until), undefined, before);
  }
});

test('case 6: 10,000 acquires, releases and throttles from callers at once, on two shared limits and 50 throttled keys, end in no error', async () => {
  const limiters = await bridges(main.at, CALLERS);
  const [a, b] = [{ key: key('a'), calls: 100_000, perMs: 60_000, concurrent: 30 }, { key: key('b'), calls: 50_000, perMs: 60_000, concurrent: 10 }];
  const throttled = Array.from({ length: 50 }, (_, i) => key(`t${i}`));
  for (const [i, keyed] of throttled.entries()) await limiters[0]!.throttle({ key: keyed, until: new Date(Date.now() - 1_000 - i).toISOString() });
  const pick = <T>(xs: readonly T[]): T => xs[Math.floor(Math.random() * xs.length)]!;
  const counts = { acquire: 0, granted: 0, release: 0, throttle: 0, errors: 0 };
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
            const answer = await limiter.acquire(ask(Math.random() < 0.5 ? [a, b] : [b, a], { key: pick(throttled), holdMs: 2_000 }));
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
          errors.add(String(Reflect.get(Object(error), 'message')));
        }
      }
    }),
  );
  console.log(`case 6: ${JSON.stringify(counts)}`);
  assert.equal(counts.errors, 0, [...errors].join('; '));
});

test('case 8: two releases declaring "90 per 6 s" apart, one with burst 84, pass no more than 85 in any 6 s', async () => {
  const limiters = await bridges(main.at, CALLERS);
  const shared = key('x');
  const plain = { key: shared, calls: 90, perMs: 6_000 };
  const burst = { ...plain, burst: 84 };
  assert.ok((await limiters[0]!.acquire(ask([burst]))).granted);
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

test('case 1: callers retrying at once on "10 per 2 s" pass at most 9 in any 2 s, and their total is within one of the bucket plus the refill', async () => {
  const limiters = await bridges(main.at, CALLERS);
  const rate = { key: key('search'), calls: 10, perMs: 2_000 };
  const grants = await greedy(limiters, { request: () => ask([rate]), end: Date.now() + 30_000 });
  const { bucket, refill } = bucketOf(rate);
  console.log(`case 1: ${grants.length} grants in 30 s, at most ${mostInWindow(grants, rate.perMs)} in any 2 s; ${totalBreach(grants, { bucket, refill, perMs: rate.perMs }) ?? 'total within one of the bucket plus the refill'}`);
  assert.equal(windowBreach(grants, { perMs: rate.perMs, most: 9 }), undefined);
  assert.equal(totalBreach(grants, { bucket, refill, perMs: rate.perMs }), undefined);
});

test('after a hold on "900 a minute" ends, eight callers at once resume at the steady rate: one token at its end, refilled from then', async () => {
  const limiters = await bridges(main.at, CALLERS);
  const rate = { key: key('after-hold'), calls: 900, perMs: 60_000 };
  const caller = key('held');
  // One call leaves 212.75 tokens: without the rule the hold's end would pass the bucket at once.
  assert.ok((await limiters[0]!.acquire(ask([rate], { key: caller }))).granted);
  const until = Date.now() + 3_000;
  await limiters[0]!.throttle({ key: caller, until: new Date(until).toISOString() });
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

test('case 2: callers naming two limits in shuffled order, one short, meet no deadlock, and the short row spent a token for each grant', async () => {
  const limiters = await bridges(main.at, CALLERS);
  const wide = { key: key('wide'), calls: 600, perMs: 60_000 };
  const short = { key: key('short'), calls: 10, perMs: 2_000 };
  assert.ok((await limiters[0]!.acquire(ask([wide, short]))).granted);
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

// ── 5. The contract ──────────────────────────────────────────────────────────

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

// ── 6. Shared counts, kept connections, a refused address, TLS ──────────────

test('a second bridge on the same database shares the count, and opening again changes nothing', async () => {
  const [first, second] = await bridges(main.at, 2);
  await first!.open();
  const place = { key: key('shared'), concurrent: 2 };
  assert.ok((await first!.acquire(ask([place]))).granted);
  assert.ok((await second!.acquire(ask([place]))).granted);
  assert.ok(!(await first!.acquire(ask([place]))).granted, 'both processes counted');
  const throttled = key('throttled');
  await second!.throttle({ key: throttled, until: new Date(Date.now() + 60_000).toISOString() });
  assert.ok(!(await first!.acquire(ask([], { key: throttled }))).granted, 'a throttle one process reports holds on the other');
});

test('40 acquires across two processes at once grant exactly 5 of a limit of 5 at once', async () => {
  const pair = await bridges(main.at, 2);
  const place = { key: key('race'), concurrent: 5 };
  const answers = await Promise.all(Array.from({ length: 40 }, (_, i) => pair[i % 2]!.acquire(ask([place]))));
  assert.equal(answers.filter((answer) => answer.granted).length, 5);
});

test('connections are kept: 20 acquires and releases through one bridge use at most 8, the oldest opened before the second acquire; stopping the bridge closes them within 2 s', async () => {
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
  const [count, oldest] = psql(`select count(*), extract(epoch from min(backend_start)) * 1000 from pg_stat_activity where application_name = '${APPLICATION}'`)[0] ?? [];
  console.log(`kept: ${count} connections after 20 acquires and releases`);
  assert.ok(Number(count) >= 1 && Number(count) <= 8, `${count} connections`);
  assert.ok(Number(oldest) < afterFirst, 'the oldest connection was opened before the second acquire');
  await limiter.close();
  let left = moduleSessions();
  for (const stopped = Date.now(); left > 0 && Date.now() - stopped < 2_000; left = moduleSessions()) await sleep(100);
  assert.equal(left, 0, 'the connections of a stopped bridge are closed within 2 s');
});

// The module takes the database's host and port out of what it answers (its settings hold the
// password beside them), so the refusal says "the database's address", not 127.0.0.1:1.
test("connect with a url naming an address nothing listens on fails as the database's address refused, and writes no secrets entry", async () => {
  const at = await postgresLimiterProject(URL, { schema: freshSchema(), cacheDir: CACHE, connect: false });
  projects.push(at);
  const refused = await at.run('connect', 'limiter=@lf/postgres', '--yes', '--setting', 'url=postgres://postgres:lf-test@127.0.0.1:1/postgres?sslmode=disable');
  assert.notEqual(refused.code, 0, refused.out);
  assert.match(refused.out, /limiter=@lf\/postgres: limiter\.open: the database: the database's address: Connection refused/, refused.out);
  assert.ok(!refused.out.includes('lf-test'), 'the password is not shown');
  const secrets = join(at.dir, '.lf/secrets.yaml');
  assert.ok(!existsSync(secrets) || !readFileSync(secrets, 'utf8').includes('limiter_postgres'), 'no secrets entry');
});

const TLS_URL = process.env.LF_TEST_POSTGRES_TLS_URL;
const TLS_ROOTS = process.env.LF_TEST_POSTGRES_TLS_ROOTS;
const NO_TLS = TLS_URL === undefined || TLS_ROOTS === undefined ? 'LF_TEST_POSTGRES_TLS_URL and LF_TEST_POSTGRES_TLS_ROOTS are not set' : undefined;

test('over TLS with sslmode=verify-full and lf_tls_roots: the contract\'s first case passes, and the module\'s connections use TLS', { skip: NO_TLS }, async () => {
  assert.ok(TLS_URL !== undefined && TLS_ROOTS !== undefined);
  const at = await postgresLimiterProject(TLS_URL, { schema: freshSchema(), cacheDir: CACHE, tlsRoots: resolve(TLS_ROOTS) });
  projects.push(at);
  const limiter = bridge(at);
  opened.push(limiter);
  await limiter.open();
  const first = limiterContractCases[0];
  assert.ok(first !== undefined);
  await first.run(limiter);
  // psql reads the server without the module's roots: encrypted, the certificate not checked.
  const tls = psql(`select s.ssl from pg_stat_ssl s join pg_stat_activity a using (pid) where a.application_name = '${APPLICATION}'`, TLS_URL.replace('sslmode=verify-full', 'sslmode=require'));
  assert.ok(tls.length > 0 && tls.every(([ssl]) => ssl === 't'), JSON.stringify(tls));
});
