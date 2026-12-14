// The kit's ModuleStateStore over Postgres, so an embedder writes no counting.
// Every call is one statement on a connection the embedder lends: a write and
// each delete call a procedure that does all its work in a transaction of its
// own, so the embedder supplies no transactions and the kit imports no
// database driver. The statements are the files in state_postgres/, word for
// word (a test holds the two together), with `{schema}` filled in.

import { CALL_ENDED, notACursor, notEnded, StateRefusal } from './module_state';
import type { ModuleStateStore, StateEntry, WriteAnswer } from './module_state';

/** One connection of the embedder's, lent for one statement. */
export interface PostgresConnection {
  /** Runs one statement with its parameters and answers its rows, as `pg` does. */
  query(text: string, params: unknown[]): Promise<{ rows: unknown[] }>;
  /** Gives the connection back; with an error, one the pool should not lend again, as `pg`'s own `pool.query` does. */
  release(error?: Error): void;
}

export interface PostgresModuleStateOptions {
  /** Lends one connection, which the kit releases after its statement: a `pg`
   *  pool's `connect` as it is, `() => pool.connect()`. The kit takes the
   *  connection before it sends a write, so a write whose call ended while it
   *  waited for one is never sent. Lend a connection no other caller uses
   *  until the kit releases it: a connection lent twice would queue the second
   *  statement behind the first, and it would be sent after its call's
   *  `ended` was asked. Never lend a connection inside a transaction you
   *  opened: a write refuses to run there, because its row lock would last
   *  until you commit. */
  connect: () => Promise<PostgresConnection>;
  /** The schema the tables and procedures are made in, an identifier of lower
   *  case letters, digits and underscores. Default `lf_module_state`. */
  schema?: string;
}

/** What a module is told when Postgres gave up on a call that changed nothing:
 *  a row lock held past 2 seconds, the pool's statement timeout, a
 *  serialisation failure or a deadlock. */
export const STORE_BUSY = 'the module state store was busy and changed nothing; try again';

/** Postgres's codes for a call it gave up on whole, rolling back what it had done. */
const GAVE_UP_WHOLE: ReadonlySet<string> = new Set([
  '55P03', // lock_not_available: the lock timeout
  '57014', // query_canceled: a statement timeout, or a cancel
  '40001', // serialization_failure
  '40P01', // deadlock_detected
]);
/** What a call meets when setup's tables or routines are gone since it ran: a setup
 *  rolled back with the embedder's transaction, or a schema dropped. */
const MADE_NO_MORE: ReadonlySet<string> = new Set([
  '42P01', // undefined_table
  '3F000', // invalid_schema_name
  '42883', // undefined_function
]);
const NOT_A_CURSOR = 'LFC01';
const OTHER_COLUMNS = 'LFS01';
const INSIDE_A_TRANSACTION = '2D000';

const SCHEMA_NAME = /^[a-z_][a-z0-9_]{0,62}$/;
/** Names Postgres keeps for its own schemas. */
const SYSTEM_SCHEMA = /^(pg_|information_schema$)/;
const SETUP_TRIES = 3;

// statements:begin (generated from state_postgres/*.sql; a test holds them equal)
const READY = `select to_regclass('{schema}.module_state') is not null
  and to_regclass('{schema}.module_state_place_idx') is not null
  and to_regclass('{schema}.module_state_usage') is not null
  and to_regclass('{schema}.module_state_usage_module_idx') is not null
  and (select count(*) from pg_attribute a where a.attrelid = to_regclass('{schema}.module_state') and a.attnum > 0 and not a.attisdropped
    and (a.attname::text, format_type(a.atttypid, a.atttypmod)) in (('tenant', 'text'), ('state_id', 'text'), ('module', 'text'), ('key', 'text'), ('value', 'text'), ('place', 'bigint'))) = 6
  and (select count(*) from pg_attribute a where a.attrelid = to_regclass('{schema}.module_state_usage') and a.attnum > 0 and not a.attisdropped
    and (a.attname::text, format_type(a.atttypid, a.atttypmod)) in (('tenant', 'text'), ('state_id', 'text'), ('module', 'text'), ('keys', 'bigint'), ('bytes', 'bigint'), ('next_place', 'bigint'))) = 6
  and to_regprocedure('{schema}.write_v1(text, text, text, text, text, boolean, text, bigint, bigint, bigint, bigint, text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.delete_state_v1(text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.delete_module_v1(text, text, bigint, bigint)') is not null
  and to_regprocedure('{schema}.entries_v1(text, text, text, text, text)') is not null as ready`;
const SETUP = `do $setup$
begin
  -- Every lock setup waits on, the advisory lock among them, is given up after
  -- 2 seconds (55P03): a module's call waits on setup, and holds its turn meanwhile.
  perform set_config('lock_timeout', '2s', true);
  -- Processes that start at once take turns here; each makes only what is still missing.
  perform pg_advisory_xact_lock(hashtext('lf-module-state:{schema}'));
  -- A size is the UTF-8 bytes of a key and its value (octet_length), as listen-fire counts it.
  if (select pg_encoding_to_char(encoding) from pg_database where datname = current_database()) <> 'UTF8' then
    raise exception 'module state needs a database whose encoding is UTF8: a size is counted in UTF-8 bytes';
  end if;
  create schema if not exists {schema};
  create table if not exists {schema}.module_state (
    tenant text not null,
    state_id text not null,
    module text not null,
    key text not null,
    value text not null,
    place bigint not null,
    primary key (tenant, state_id, module, key)
  );
  -- A table of this name made by something else would read ready by its name alone.
  if (select count(*) from pg_attribute a where a.attrelid = to_regclass('{schema}.module_state') and a.attnum > 0 and not a.attisdropped
    and (a.attname::text, format_type(a.atttypid, a.atttypmod)) in (('tenant', 'text'), ('state_id', 'text'), ('module', 'text'), ('key', 'text'), ('value', 'text'), ('place', 'bigint'))) <> 6 then
    raise exception using errcode = 'LFS01', message = 'module state cannot use the table {schema}.module_state: it lacks the columns module state keeps; drop it, or give postgresModuleState another schema';
  end if;
  -- Only when missing: CREATE INDEX takes a lock on its table even when the
  -- index is there, and a setup running beside writes would deadlock them.
  if to_regclass('{schema}.module_state_place_idx') is null then
    create index module_state_place_idx on {schema}.module_state (tenant, state_id, module, place);
  end if;
  create table if not exists {schema}.module_state_usage (
    tenant text not null,
    state_id text not null,
    module text not null,
    keys bigint not null,
    bytes bigint not null,
    next_place bigint not null,
    primary key (tenant, state_id, module)
  );
  if (select count(*) from pg_attribute a where a.attrelid = to_regclass('{schema}.module_state_usage') and a.attnum > 0 and not a.attisdropped
    and (a.attname::text, format_type(a.atttypid, a.atttypmod)) in (('tenant', 'text'), ('state_id', 'text'), ('module', 'text'), ('keys', 'bigint'), ('bytes', 'bigint'), ('next_place', 'bigint'))) <> 6 then
    raise exception using errcode = 'LFS01', message = 'module state cannot use the table {schema}.module_state_usage: it lacks the columns module state keeps; drop it, or give postgresModuleState another schema';
  end if;
  if to_regclass('{schema}.module_state_usage_module_idx') is null then
    create index module_state_usage_module_idx on {schema}.module_state_usage (tenant, module);
  end if;

  if to_regprocedure('{schema}.write_v1(text, text, text, text, text, boolean, text, bigint, bigint, bigint, bigint, text, text, bigint, bigint)') is null then
    -- One write: the state's usage row is locked before the key is read, so
    -- every writer of the state takes its turn, and the limits are checked
    -- in Rust's order in the same transaction that writes. A refusal, a
    -- mismatch and a removal of nothing roll back, so they change nothing.
    create procedure {schema}.write_v1(
      p_tenant text, p_state_id text, p_module text, p_key text, p_value text, p_conditional boolean, p_expected text,
      p_state_keys bigint, p_state_bytes bigint, p_module_bytes bigint, p_tenant_bytes bigint,
      inout answer text, inout held text, inout would_keys bigint, inout would_bytes bigint)
    language plpgsql as $write$
    declare
      had_keys bigint;
      had_bytes bigint;
      first_place bigint;
      grown bigint;
      total bigint;
    begin
      -- Postgres refuses this inside a transaction the caller opened (2D000),
      -- which would hold the row lock below until the caller commits.
      commit;
      set transaction isolation level read committed;
      perform set_config('lock_timeout', '2s', true);
      -- An upsert locks the row whether it made it or found it, and waits out a delete under way.
      insert into {schema}.module_state_usage as u (tenant, state_id, module, keys, bytes, next_place)
        values (p_tenant, p_state_id, p_module, 0, 0, 1)
        on conflict (tenant, state_id, module) do update set next_place = u.next_place
        returning u.keys, u.bytes, u.next_place into had_keys, had_bytes, first_place;
      select s.value into held from {schema}.module_state s
        where s.tenant = p_tenant and s.state_id = p_state_id and s.module = p_module and s.key = p_key;
      if p_conditional and (held collate "C") is distinct from (p_expected collate "C") then
        answer := 'changed';
        rollback;
        return;
      end if;
      if p_value is null then
        answer := 'written';
        if held is null then
          rollback;
          return;
        end if;
        delete from {schema}.module_state s
          where s.tenant = p_tenant and s.state_id = p_state_id and s.module = p_module and s.key = p_key;
        update {schema}.module_state_usage u set keys = had_keys - 1, bytes = had_bytes - octet_length(p_key) - octet_length(held)
          where u.tenant = p_tenant and u.state_id = p_state_id and u.module = p_module;
        held := null;
        return;
      end if;
      would_keys := had_keys + case when held is null then 1 else 0 end;
      would_bytes := had_bytes - coalesce(octet_length(p_key) + octet_length(held), 0) + octet_length(p_key) + octet_length(p_value);
      if would_keys > p_state_keys or would_bytes > p_state_bytes then
        answer := 'state';
        held := null;
        rollback;
        return;
      end if;
      grown := would_bytes - had_bytes;
      if grown > 0 then
        -- Sums, not locked: two states written at once may each pass a total by one value, as in listen-fire.
        select coalesce(sum(u.bytes), 0) + grown into total from {schema}.module_state_usage u where u.tenant = p_tenant and u.module = p_module;
        if total > p_module_bytes then
          answer := 'module';
          held := null;
          would_keys := null;
          would_bytes := total;
          rollback;
          return;
        end if;
        select coalesce(sum(u.bytes), 0) + grown into total from {schema}.module_state_usage u where u.tenant = p_tenant;
        if total > p_tenant_bytes then
          answer := 'tenant';
          held := null;
          would_keys := null;
          would_bytes := total;
          rollback;
          return;
        end if;
      end if;
      insert into {schema}.module_state (tenant, state_id, module, key, value, place)
        values (p_tenant, p_state_id, p_module, p_key, p_value, first_place)
        on conflict (tenant, state_id, module, key) do update set value = excluded.value;
      update {schema}.module_state_usage u
        set keys = would_keys, bytes = would_bytes, next_place = u.next_place + case when held is null then 1 else 0 end
        where u.tenant = p_tenant and u.state_id = p_state_id and u.module = p_module;
      answer := 'written';
      held := null;
      would_keys := null;
      would_bytes := null;
    end
    $write$;
  end if;

  if to_regprocedure('{schema}.delete_state_v1(text, text, bigint, bigint)') is null then
    -- Every module's keys and usage rows under one state id.
    create procedure {schema}.delete_state_v1(p_tenant text, p_state_id text, inout deleted_keys bigint, inout deleted_states bigint)
    language plpgsql as $delete_state$
    declare
      locked text[];
    begin
      commit;
      set transaction isolation level read committed;
      perform set_config('lock_timeout', '2s', true);
      -- Lock each usage row there is, in one order every delete takes, so
      -- each writer of these states has committed or waits for this delete.
      locked := array(select u.module from {schema}.module_state_usage u
        where u.tenant = p_tenant and u.state_id = p_state_id order by u.state_id, u.module for update);
      -- One statement, so one snapshot, and only the states locked above: no
      -- writer can change them now. A state whose usage row was made after
      -- the lock is left whole, its row and its keys, for a later delete.
      with gone_keys as (
        delete from {schema}.module_state s
        where s.tenant = p_tenant and s.state_id = p_state_id and s.module = any(locked) returning 1
      ), gone_states as (
        delete from {schema}.module_state_usage u
        where u.tenant = p_tenant and u.state_id = p_state_id and u.module = any(locked) returning 1
      )
      select (select count(*) from gone_keys), (select count(*) from gone_states) into deleted_keys, deleted_states;
    end
    $delete_state$;
  end if;

  if to_regprocedure('{schema}.delete_module_v1(text, text, bigint, bigint)') is null then
    -- Every state id's keys and usage rows of one module.
    create procedure {schema}.delete_module_v1(p_tenant text, p_module text, inout deleted_keys bigint, inout deleted_states bigint)
    language plpgsql as $delete_module$
    declare
      locked text[];
    begin
      commit;
      set transaction isolation level read committed;
      perform set_config('lock_timeout', '2s', true);
      -- As delete_state_v1, in the same order of rows.
      locked := array(select u.state_id from {schema}.module_state_usage u
        where u.tenant = p_tenant and u.module = p_module order by u.state_id, u.module for update);
      with gone_keys as (
        delete from {schema}.module_state s
        where s.tenant = p_tenant and s.module = p_module and s.state_id = any(locked) returning 1
      ), gone_states as (
        delete from {schema}.module_state_usage u
        where u.tenant = p_tenant and u.module = p_module and u.state_id = any(locked) returning 1
      )
      select (select count(*) from gone_keys), (select count(*) from gone_states) into deleted_keys, deleted_states;
    end
    $delete_module$;
  end if;

  if to_regprocedure('{schema}.entries_v1(text, text, text, text, text)') is null then
    -- One page of a listing: keys under the prefix in the order first
    -- written, after the cursor's place, up to 1048576 bytes unless the first
    -- entry alone is larger. A last row with no key carries the cursor of the
    -- next page, when there is one.
    create function {schema}.entries_v1(p_tenant text, p_state_id text, p_module text, p_prefix text, p_after text)
    returns table (entry_key text, entry_value text, next_cursor text)
    language plpgsql volatile as $entries$
    declare
      after_place bigint;
      page_bytes bigint := 0;
      given integer := 0;
      last_place bigint;
      entry record;
    begin
      if p_after is null then
        after_place := 0;
      else
        -- As Rust's parse::<i64>: a sign, decimal digits, in range. Postgres's
        -- own cast would take ' 5', '1_000' and '0x10' as well.
        if p_after ~ '^[+-]?[0-9]+$' then
          if p_after::numeric between -9223372036854775808 and 9223372036854775807 then
            after_place := p_after::bigint;
          end if;
        end if;
        if after_place is null then
          raise exception using errcode = 'LFC01', message = format('"%s" is not a cursor this module state gave', p_after);
        end if;
      end if;
      for entry in
        select s.place, s.key, s.value from {schema}.module_state s
        where s.tenant = p_tenant and s.state_id = p_state_id and s.module = p_module and s.place > after_place
          and left(s.key, char_length(p_prefix)) = p_prefix
        order by s.place
      loop
        if given > 0 and page_bytes + octet_length(entry.key) + octet_length(entry.value) > 1048576 then
          entry_key := null;
          entry_value := null;
          next_cursor := last_place::text;
          return next;
          return;
        end if;
        page_bytes := page_bytes + octet_length(entry.key) + octet_length(entry.value);
        given := given + 1;
        last_place := entry.place;
        entry_key := entry.key;
        entry_value := entry.value;
        next_cursor := null;
        return next;
      end loop;
    end
    $entries$;
  end if;
end
$setup$`;
const GET = `select value from {schema}.module_state where tenant = $1::text and state_id = $2::text and module = $3::text and key = $4::text`;
const ENTRIES = `select entry_key, entry_value, next_cursor from {schema}.entries_v1($1::text, $2::text, $3::text, $4::text, $5::text)`;
const WRITE = `call {schema}.write_v1($1::text, $2::text, $3::text, $4::text, $5::text, $6::boolean, $7::text, $8::bigint, $9::bigint, $10::bigint, $11::bigint, null, null, null, null)`;
const DELETE_STATE = `call {schema}.delete_state_v1($1::text, $2::text, null, null)`;
const DELETE_MODULE = `call {schema}.delete_module_v1($1::text, $2::text, null, null)`;
const BOUNDED = `select current_setting('statement_timeout') <> '0' as bounded`;
// statements:end

/** The statements as the files hold them, `{schema}` unfilled. */
export const POSTGRES_STATEMENTS: Readonly<Record<'ready' | 'setup' | 'get' | 'entries' | 'write' | 'delete-state' | 'delete-module' | 'bounded', string>> = Object.freeze({
  ready: READY,
  setup: SETUP,
  get: GET,
  entries: ENTRIES,
  write: WRITE,
  'delete-state': DELETE_STATE,
  'delete-module': DELETE_MODULE,
  bounded: BOUNDED,
});

function field(row: unknown, name: string): unknown {
  return typeof row === 'object' && row !== null ? Reflect.get(row, name) : undefined;
}

function textOf(row: unknown, name: string): string | undefined {
  const value = field(row, name);
  if (value === null || value === undefined) return undefined;
  if (typeof value !== 'string') throw new Error(`the module state store answered ${name} that is not text: ${String(value)}`);
  return value;
}

/** A boolean as Postgres drivers answer it: `pg` as a boolean, or as text (`t`) when its type parser is set so. */
function isTrue(row: unknown, name: string): boolean {
  const value = field(row, name);
  return value === true || value === 't' || value === 'true';
}

/** A bigint comes back as text from `pg`, as a number or a bigint from other drivers. */
function countOf(row: unknown, name: string): number {
  const value = field(row, name);
  const count = typeof value === 'string' || typeof value === 'bigint' || typeof value === 'number' ? Number(value) : Number.NaN;
  if (!Number.isSafeInteger(count)) throw new Error(`the module state store answered ${name} that is not a count: ${String(value)}`);
  return count;
}

function codeOf(error: unknown): unknown {
  return typeof error === 'object' && error !== null ? Reflect.get(error, 'code') : undefined;
}

const gaveUpWhole = (error: unknown): boolean => {
  const code = codeOf(error);
  return typeof code === 'string' && GAVE_UP_WHOLE.has(code);
};

/** What a database error becomes: a refusal the module is told, or the error
 *  itself, which the host logs and tells the module as a store failure (a lost
 *  connection among them: the write may have landed). */
function translated(error: unknown): unknown {
  if (gaveUpWhole(error)) return new StateRefusal(STORE_BUSY);
  if (codeOf(error) === INSIDE_A_TRANSACTION) {
    return new Error('module state was called inside a transaction the caller opened: lend postgresModuleState connections of a pool, so each call runs on its own', { cause: error });
  }
  return error;
}

/** The kit's store over Postgres. Its tables and procedures are made on its
 *  first call, if this release's are not all there yet; processes that start
 *  at once take turns making them. */
export function postgresModuleState(options: PostgresModuleStateOptions): ModuleStateStore {
  const schema = options.schema ?? 'lf_module_state';
  if (!SCHEMA_NAME.test(schema) || SYSTEM_SCHEMA.test(schema)) {
    throw new Error(`a module state schema is lower case letters, digits and underscores, 1 to 63 of them, starting with a letter or underscore, and not pg_ or information_schema; this one is ${JSON.stringify(schema)}`);
  }
  // Quoted, so a name Postgres reserves (user, order) is a name like any other.
  const sql = (statement: string): string => statement.replaceAll('{schema}', `"${schema}"`);

  /** `work` on one lent connection, released after it. A refusal leaves the
   *  connection as it was (unused, or rolled back by Postgres); with any other
   *  error it is released with the error, so the pool does not lend it again. */
  const lent = async <T>(work: (connection: PostgresConnection) => Promise<T>): Promise<T> => {
    const connection = await options.connect();
    let answer: T;
    try {
      answer = await work(connection);
    } catch (error) {
      // A thrown value that is not an Error is as unknown as one that is: drop that connection too.
      connection.release(error instanceof StateRefusal ? undefined : error instanceof Error ? error : new Error(`a non-Error was thrown: ${String(error)}`));
      throw error;
    }
    connection.release();
    return answer;
  };

  const setUpOnce = (connection: PostgresConnection): Promise<void> => {
    const attempt = async (tries: number): Promise<void> => {
      if (isTrue((await connection.query(sql(READY), [])).rows[0], 'ready')) return;
      if (tries === SETUP_TRIES) throw new Error(`module state's setup ran ${SETUP_TRIES} times in the schema ${schema}, and its tables and routines still do not read ready`);
      try {
        await connection.query(sql(SETUP), []);
      } catch (error) {
        // Waiting is bounded at the lock: the next call tries again.
        if (gaveUpWhole(error)) throw new StateRefusal(STORE_BUSY);
        // A setup that ran beside another can fail on what the other made meanwhile; the next try finds it.
        if (codeOf(error) === OTHER_COLUMNS || tries + 1 === SETUP_TRIES) throw error;
      }
      return attempt(tries + 1);
    };
    return attempt(0);
  };
  let setUp: Promise<void> | undefined;
  const ready = (): Promise<void> => {
    setUp ??= lent(setUpOnce).catch((error: unknown) => {
      setUp = undefined;
      throw error;
    });
    return setUp;
  };

  /** One statement, sent only if the call it serves has not ended by the time a connection is lent. */
  const rows = async (statement: string, { params, ended = notEnded }: { params: unknown[]; ended?: () => boolean }): Promise<unknown[]> => {
    await ready();
    return lent(async (connection) => {
      if (ended()) throw new StateRefusal(CALL_ENDED);
      try {
        return (await connection.query(sql(statement), params)).rows;
      } catch (error) {
        const code = codeOf(error);
        if (typeof code === 'string' && MADE_NO_MORE.has(code)) setUp = undefined;
        throw translated(error);
      }
    });
  };

  return {
    async get(at, key) {
      return textOf((await rows(GET, { params: [at.tenant, at.stateId, at.module, key] }))[0], 'value');
    },

    async entries(at, prefix, after) {
      const found = await rows(ENTRIES, { params: [at.tenant, at.stateId, at.module, prefix, after ?? null] }).catch((error: unknown) => {
        throw codeOf(error) === NOT_A_CURSOR && after !== undefined ? new StateRefusal(notACursor(after)) : error;
      });
      const entries: StateEntry[] = [];
      let next: string | undefined;
      for (const row of found) {
        const key = textOf(row, 'entry_key');
        if (key === undefined) next = textOf(row, 'next_cursor');
        else entries.push({ key, value: textOf(row, 'entry_value') ?? '' });
      }
      return { entries, next };
    },

    async write(at, change) {
      const { key, value, only, limits } = change;
      const params = [at.tenant, at.stateId, at.module, key, value ?? null, only !== undefined, only?.expected ?? null, limits.stateKeys, limits.stateBytes, limits.moduleBytes, limits.tenantBytes];
      const row = (await rows(WRITE, { params, ended: change.ended }))[0];
      const answer = textOf(row, 'answer');
      switch (answer) {
        case 'written':
          return { kind: 'written' };
        case 'changed':
          return { kind: 'changed', current: textOf(row, 'held') };
        case 'state':
          return { kind: 'refused', limit: 'state', keys: countOf(row, 'would_keys'), bytes: countOf(row, 'would_bytes') };
        case 'module':
        case 'tenant':
          return { kind: 'refused', limit: answer, bytes: countOf(row, 'would_bytes') } satisfies WriteAnswer;
        default:
          throw new Error(`the module state store answered a write with ${JSON.stringify(answer)}`);
      }
    },

    async deleteState({ tenant, stateId, ended }) {
      return { keys: countOf((await rows(DELETE_STATE, { params: [tenant, stateId], ended }))[0], 'deleted_keys') };
    },

    async deleteModule({ tenant, module, ended }) {
      const row = (await rows(DELETE_MODULE, { params: [tenant, module], ended }))[0];
      return { keys: countOf(row, 'deleted_keys'), states: countOf(row, 'deleted_states') };
    },

    async boundsCalls() {
      return isTrue((await rows(BOUNDED, { params: [] }))[0], 'bounded');
    },
  };
}
