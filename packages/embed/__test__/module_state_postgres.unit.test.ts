// The kit's Postgres store against a real Postgres, in a schema of its own
// that the run drops. It runs only when LF_MODULE_STATE_TEST_POSTGRES_URL
// names a database, and says so when it does not. Each "process" is a pool
// of its own, so two stores never share a connection.
//
//   LF_MODULE_STATE_TEST_POSTGRES_URL=postgres://… pnpm test -- module_state_postgres

import { randomUUID } from 'node:crypto';

import { Client, Pool } from 'pg';
import type { PoolConfig } from 'pg';
import { checkModuleStateStore, limitedModuleState, postgresModuleState, STATE_LIMITS, STORE_BUSY, StateRefusal } from 'module-kit';
import type { ModuleStateStore, StateAt, StateLimits, WriteAnswer } from 'module-kit';

const URL_VARIABLE = 'LF_MODULE_STATE_TEST_POSTGRES_URL';
const url = process.env[URL_VARIABLE];
const MODULE = '@lf-test/keeper';

// A test of its own, so a run without a database says so in its results.
(url === undefined ? it : it.skip)(`module state on Postgres is skipped: ${URL_VARIABLE} names no database`, () => {
  // eslint-disable-next-line no-console
  console.log(`module state on Postgres: skipped, as ${URL_VARIABLE} names no database`);
});

const described = url === undefined ? describe.skip : describe;

described('module state on Postgres', () => {
  const schema = `lf_module_state_test_${randomUUID().replace(/-/g, '').slice(0, 12)}`;
  const pools: Pool[] = [];
  const clients: Client[] = [];

  const poolOf = (config: PoolConfig = {}): Pool => {
    const pool = new Pool({ connectionString: url, max: 8, ...config });
    // A backend the test terminates on purpose answers its idle clients with an error.
    pool.on('error', () => undefined);
    pools.push(pool);
    return pool;
  };
  const clientOf = async (): Promise<Client> => {
    const client = new Client({ connectionString: url });
    client.on('error', () => undefined);
    await client.connect();
    clients.push(client);
    return client;
  };
  const storeOver = (pool: Pool, inSchema = schema): ModuleStateStore => postgresModuleState({ query: (text, params) => pool.query(text, params), schema: inSchema });

  let admin: Pool;
  beforeAll(() => {
    admin = poolOf();
  });

  afterAll(async () => {
    for (const client of clients) await client.end().catch(() => undefined);
    await admin.query(`drop schema if exists ${schema} cascade`);
    for (const extra of extraSchemas) await admin.query(`drop schema if exists ${extra} cascade`);
    await Promise.all(pools.map((pool) => pool.end().catch(() => undefined)));
  });
  const extraSchemas: string[] = [];

  /** Every state whose usage row differs from a recount of its keys, and every key with no usage row. */
  const mismatches = async (inSchema = schema): Promise<unknown[]> =>
    (
      await admin.query(`
        select coalesce(u.tenant, k.tenant) tenant, coalesce(u.state_id, k.state_id) state_id, coalesce(u.module, k.module) module,
               u.keys usage_keys, u.bytes usage_bytes, k.keys, k.bytes
        from ${inSchema}.module_state_usage u
        full outer join (
          select tenant, state_id, module, count(*) keys, sum(octet_length(key) + octet_length(value)) bytes
          from ${inSchema}.module_state group by tenant, state_id, module
        ) k on u.tenant = k.tenant and u.state_id = k.state_id and u.module = k.module
        where coalesce(u.keys, -1) <> coalesce(k.keys, 0) or coalesce(u.bytes, -1) <> coalesce(k.bytes, 0)`)
    ).rows;

  const tenantOf = () => `t-${randomUUID().slice(0, 8)}`;
  const write = (store: ModuleStateStore, at: StateAt, change: { key: string; value: string | undefined; limits?: StateLimits }): Promise<WriteAnswer> =>
    store.write(at, { key: change.key, value: change.value, only: undefined, limits: change.limits ?? STATE_LIMITS });
  const elapsed = async <T>(work: () => Promise<T>): Promise<{ answer: T | unknown; ms: number }> => {
    const started = Date.now();
    const answer = await work().catch((error: unknown) => error);
    return { answer, ms: Date.now() - started };
  };

  /** The pid of the backend running a statement that names `text`, once it is waiting on a lock. */
  const waitingOn = async (text: string): Promise<number> => {
    for (let tries = 0; tries < 100; tries += 1) {
      const found = await admin.query(`select pid from pg_stat_activity where wait_event_type = 'Lock' and query like $1 and pid <> pg_backend_pid()`, [`%${text}%`]);
      const pid = found.rows[0]?.pid;
      if (typeof pid === 'number') return pid;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    throw new Error(`no backend waited on a lock running ${text}`);
  };

  it('passes the check, its two stores over two pools of their own', async () => {
    const pools = [poolOf(), poolOf()];
    let opened = 0;
    const found = await checkModuleStateStore({ open: () => storeOver(pools[opened++ % 2]), rounds: 25 });
    expect(found).toEqual([]);
  }, 120_000);

  it('sets up once from four processes that start at once on an empty schema', async () => {
    const fresh = `lf_module_state_setup_${randomUUID().replace(/-/g, '').slice(0, 12)}`;
    extraSchemas.push(fresh);
    const stores = Array.from({ length: 4 }, () => storeOver(poolOf(), fresh));
    const at = { tenant: tenantOf(), stateId: 's', module: MODULE };
    const answers = await Promise.all(stores.map((store, each) => write(store, at, { key: `k${each}`, value: '1' })));
    expect(answers).toEqual(Array(4).fill({ kind: 'written' }));
    expect(await mismatches(fresh)).toEqual([]);
  }, 60_000);

  it('sets up again when one routine of this release is missing', async () => {
    const store = storeOver(poolOf());
    const at = { tenant: tenantOf(), stateId: 's', module: MODULE };
    await write(store, at, { key: 'k', value: '1' });
    await admin.query(`drop procedure ${schema}.write_v1`);
    expect(await write(storeOver(poolOf()), at, { key: 'k2', value: '2' })).toEqual({ kind: 'written' });
  });

  it('keeps the count of a state whose deletes race its writes, over many rounds', async () => {
    const one = storeOver(poolOf());
    const two = storeOver(poolOf());
    const tenant = tenantOf();
    for (let round = 0; round < 150; round += 1) {
      const at = { tenant, stateId: `s${round % 5}`, module: MODULE };
      const other = { ...at, module: `${MODULE}-two` };
      await Promise.all([
        write(one, at, { key: `a${round}`, value: '"x"' }),
        write(two, other, { key: `b${round}`, value: '"y"' }),
        two.deleteState({ tenant, stateId: at.stateId }),
        write(one, at, { key: `a${round}`, value: undefined }),
        write(two, at, { key: 'same', value: `${round}` }),
        round % 3 === 0 ? one.deleteModule({ tenant, module: MODULE }) : Promise.resolve(),
      ]);
    }
    expect(await mismatches()).toEqual([]);
  }, 120_000);

  it('makes one key and one count of two first writes of the same key, over many rounds', async () => {
    const one = storeOver(poolOf());
    const two = storeOver(poolOf());
    const tenant = tenantOf();
    for (let round = 0; round < 100; round += 1) {
      const at = { tenant, stateId: `s${round}`, module: MODULE };
      await Promise.all([write(one, at, { key: 'k', value: '"one"' }), write(two, at, { key: 'k', value: '"two"' })]);
    }
    expect(await mismatches()).toEqual([]);
    const counted = await admin.query(`select count(*)::int n, sum(keys)::int keys from ${schema}.module_state_usage where tenant = $1`, [tenant]);
    expect(counted.rows[0]).toEqual({ n: 100, keys: 100 });
  }, 60_000);

  it('lets exactly as many distinct keys into a state as its key limit, written at once from two processes', async () => {
    const stores = [storeOver(poolOf()), storeOver(poolOf())];
    const at = { tenant: tenantOf(), stateId: 's', module: MODULE };
    const limits = { ...STATE_LIMITS, stateKeys: 5 };
    const answers = await Promise.all(Array.from({ length: 24 }, (_, each) => write(stores[each % 2], at, { key: `k${each}`, value: '1', limits })));
    expect(answers.filter((answer) => answer.kind === 'written')).toHaveLength(5);
    expect(answers.filter((answer) => answer.kind === 'refused' && answer.limit === 'state')).toHaveLength(19);
    expect(await mismatches()).toEqual([]);
  });

  it("passes a tenant's total by at most one value for each write in flight when many of its states are written at once", async () => {
    const stores = [storeOver(poolOf({ max: 10 })), storeOver(poolOf({ max: 10 }))];
    const tenant = tenantOf();
    const value = JSON.stringify('v'.repeat(98));
    const entry = 1 + value.length;
    const limits = { ...STATE_LIMITS, tenantBytes: entry * 10 };
    const inFlight = 20;
    const answers = await Promise.all(Array.from({ length: inFlight }, (_, each) => write(stores[each % 2], { tenant, stateId: `s${each}`, module: MODULE }, { key: 'k', value, limits })));
    const held = Number((await admin.query(`select coalesce(sum(bytes), 0) total from ${schema}.module_state_usage where tenant = $1`, [tenant])).rows[0].total);
    const over = Math.max(0, held - limits.tenantBytes) / entry;
    // eslint-disable-next-line no-console
    console.log(`module state on Postgres: ${inFlight} writes at once of ${entry} bytes each against a tenant total of ${limits.tenantBytes}: ${answers.filter((answer) => answer.kind === 'written').length} written, the total passed by ${over} values`);
    expect(over).toBeLessThan(inFlight);
    expect(await mismatches()).toEqual([]);
  }, 60_000);

  it('refuses a write as busy after the two second lock timeout, and changes nothing', async () => {
    const store = storeOver(poolOf());
    const at = { tenant: tenantOf(), stateId: 's', module: MODULE };
    await write(store, at, { key: 'k', value: '1' });
    const holder = await clientOf();
    await holder.query('begin');
    await holder.query(`select 1 from ${schema}.module_state_usage where tenant = $1 for update`, [at.tenant]);
    const { answer, ms } = await elapsed(() => write(store, at, { key: 'k', value: '2' }));
    await holder.query('rollback');
    // eslint-disable-next-line no-console
    console.log(`module state on Postgres: a write behind a held lock was answered after ${ms} ms`);
    expect(answer).toEqual(new StateRefusal(STORE_BUSY));
    expect(ms).toBeGreaterThanOrEqual(1900);
    expect(ms).toBeLessThan(5000);
    expect(await store.get(at, 'k')).toBe('1');
  }, 30_000);

  it("refuses a write as busy when the pool's statement timeout ends it, and changes nothing", async () => {
    const store = storeOver(poolOf({ statement_timeout: 300 }));
    const at = { tenant: tenantOf(), stateId: 's', module: MODULE };
    await write(store, at, { key: 'k', value: '1' });
    const holder = await clientOf();
    await holder.query('begin');
    await holder.query(`select 1 from ${schema}.module_state_usage where tenant = $1 for update`, [at.tenant]);
    const { answer, ms } = await elapsed(() => write(store, at, { key: 'k', value: '2' }));
    await holder.query('rollback');
    expect(answer).toEqual(new StateRefusal(STORE_BUSY));
    expect(ms).toBeLessThan(1500);
    expect(await store.get(at, 'k')).toBe('1');
  }, 30_000);

  it('answers a lost connection as a store failure, not a refusal, and changes nothing', async () => {
    const store = storeOver(poolOf());
    const at = { tenant: tenantOf(), stateId: 's', module: MODULE };
    await write(store, at, { key: 'k', value: '1' });
    const holder = await clientOf();
    await holder.query('begin');
    await holder.query(`select 1 from ${schema}.module_state_usage where tenant = $1 for update`, [at.tenant]);
    const writing = write(store, at, { key: 'k', value: '2' }).catch((error: unknown) => error);
    await admin.query('select pg_terminate_backend($1)', [await waitingOn('write_v1')]);
    const answer = await writing;
    await holder.query('rollback');
    expect(answer).toBeInstanceOf(Error);
    expect(answer).not.toBeInstanceOf(StateRefusal);
    expect(await store.get(at, 'k')).toBe('1');
    expect(await mismatches()).toEqual([]);
  }, 30_000);

  it('leaves a delete of 10,000 keys that is killed part way whole, and the next delete takes them all', async () => {
    const store = storeOver(poolOf());
    const at = { tenant: tenantOf(), stateId: 'big', module: MODULE };
    await write(store, at, { key: 'seed', value: '1' });
    await admin.query(
      `with made as (
         insert into ${schema}.module_state (tenant, state_id, module, key, value, place)
         select $1, $2, $3, 'k' || n, '1', 1 + n from generate_series(1, 9999) n returning octet_length(key) + octet_length(value) bytes
       )
       update ${schema}.module_state_usage set keys = keys + 9999, bytes = bytes + (select sum(bytes) from made), next_place = 10001
       where tenant = $1 and state_id = $2 and module = $3`,
      [at.tenant, at.stateId, at.module],
    );
    expect(await mismatches()).toEqual([]);
    // One key row held, so the delete stops part way through its keys.
    const holder = await clientOf();
    await holder.query('begin');
    await holder.query(`select 1 from ${schema}.module_state where tenant = $1 and key = 'k5000' for update`, [at.tenant]);
    const deleting = store.deleteState({ tenant: at.tenant, stateId: at.stateId }).catch((error: unknown) => error);
    await admin.query('select pg_terminate_backend($1)', [await waitingOn('delete_state_v1')]);
    expect(await deleting).toBeInstanceOf(Error);
    await holder.query('rollback');
    const left = await admin.query(`select count(*)::int n from ${schema}.module_state where tenant = $1`, [at.tenant]);
    expect(left.rows[0].n).toBe(10_000);
    expect(await mismatches()).toEqual([]);
    expect(await store.deleteState({ tenant: at.tenant, stateId: at.stateId })).toEqual({ keys: 10_000 });
    expect(await mismatches()).toEqual([]);
  }, 30_000);

  it('refuses a call made inside a transaction the caller opened, and changes nothing', async () => {
    const client = await clientOf();
    const inside = postgresModuleState({ query: (text, params) => client.query(text, params), schema });
    const at = { tenant: tenantOf(), stateId: 's', module: MODULE };
    await inside.get(at, 'k');
    await client.query('begin');
    const answer = await write(inside, at, { key: 'k', value: '1' }).catch((error: unknown) => error);
    await client.query('rollback');
    expect(answer).not.toBeInstanceOf(StateRefusal);
    expect(String(answer)).toContain('inside a transaction the caller opened');
    expect(await storeOver(admin).get(at, 'k')).toBeUndefined();
  });

  it('works the same on connections whose default isolation is serializable', async () => {
    const pools = [poolOf({ options: '-c default_transaction_isolation=serializable' }), poolOf({ options: '-c default_transaction_isolation=serializable' })];
    let opened = 0;
    expect(await checkModuleStateStore({ open: () => storeOver(pools[opened++ % 2]), rounds: 10 })).toEqual([]);
  }, 120_000);

  it('leaves whole a state whose usage row was made after a delete locked its rows: the unrestricted delete the attack drew leaves a key with no count', async () => {
    const unrestricted = `${schema}.delete_state_unrestricted`;
    await admin.query(`
      create procedure ${unrestricted}(p_tenant text, p_state_id text) language plpgsql as $p$
      declare
        keys bigint;
        states bigint;
      begin
        perform 1 from ${schema}.module_state_usage u where u.tenant = p_tenant and u.state_id = p_state_id order by u.state_id, u.module for update;
        with gone_keys as (delete from ${schema}.module_state s where s.tenant = p_tenant and s.state_id = p_state_id returning 1),
             gone_states as (delete from ${schema}.module_state_usage u where u.tenant = p_tenant and u.state_id = p_state_id returning 1)
        select (select count(*) from gone_keys), (select count(*) from gone_states) into keys, states;
      end $p$`);

    const run = async (deleting: (tenant: string) => Promise<unknown>, waitsIn: string): Promise<unknown[]> => {
      const store = storeOver(poolOf());
      const tenant = tenantOf();
      const first = { tenant, stateId: 's', module: `${MODULE}-one` };
      const late = { tenant, stateId: 's', module: `${MODULE}-two` };
      await write(store, first, { key: 'k', value: '1' });
      // The delete waits in its lock step on the first module's row.
      const holder = await clientOf();
      await holder.query('begin');
      await holder.query(`select 1 from ${schema}.module_state_usage where tenant = $1 and module = $2 for update`, [tenant, first.module]);
      const deleted = deleting(tenant);
      await waitingOn(waitsIn);
      // Meanwhile another module's first write makes its usage row, and a second writer holds that row with a key not yet committed.
      await write(store, late, { key: 'k1', value: '1' });
      const second = await clientOf();
      await second.query('begin');
      await second.query(`update ${schema}.module_state_usage set keys = keys + 1, bytes = bytes + 3 where tenant = $1 and module = $2`, [tenant, late.module]);
      await second.query(`insert into ${schema}.module_state (tenant, state_id, module, key, value, place) values ($1, 's', $2, 'k2', '1', 2)`, [tenant, late.module]);
      await holder.query('commit');
      await new Promise((resolve) => setTimeout(resolve, 200));
      await second.query('commit');
      await deleted;
      return (await mismatches()).filter((row) => Reflect.get(Object(row), 'tenant') === tenant);
    };

    const restricted = (tenant: string) => storeOver(admin).deleteState({ tenant, stateId: 's' });
    const drawn = (tenant: string) => admin.query(`call ${unrestricted}($1, 's')`, [tenant]);
    const left = await run(restricted, 'delete_state_v1');
    const broken = await run(drawn, 'delete_state_unrestricted');
    // eslint-disable-next-line no-console
    console.log(`module state on Postgres: the restricted delete left ${left.length} mismatched states; the unrestricted one left ${JSON.stringify(broken)}`);
    expect(left).toEqual([]);
    expect(broken).toHaveLength(1);
  }, 60_000);
});
