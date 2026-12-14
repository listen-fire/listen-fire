-- 0. Every new connection, once.
set statement_timeout = '10s';
set lock_timeout = '{lock_timeout}';

-- 1. The check, outside any transaction. True: setup ends here, with no DDL and no lock.
select to_regclass('{s}.limits') is not null and to_regclass('{s}.throttles') is not null as ready;

-- 2. Only when the check is false: one statement, under the advisory lock the Node limiter takes too.
-- One statement, so no round trip to the client falls inside its transaction: a client stopped part
-- way holds no lock (LIMITER-ATTACK.md finding 4). It waits 9 s for another host's setup, under the
-- 10 s statement limit. The check again is read from the catalog tables: a host that set up while
-- this one waited is seen there (to_regclass and "if not exists" can answer from this session's cache).
do $setup$
begin
  perform set_config('lock_timeout', '9s', true);
  perform pg_advisory_xact_lock(hashtext('lf-postgres-limiter:{name}'));
  if (select count(*) from pg_class c join pg_namespace n on n.oid = c.relnamespace
      where n.nspname = '{name}' and c.relname in ('limits', 'throttles') and c.relkind = 'r') < 2 then
    create schema if not exists {s};
    create table if not exists {s}.limits (key text primary key, tokens float8 not null, at float8 not null,
      bucket float8, bucket_seen float8, rate float8, rate_seen float8, held jsonb not null default '{}');
    create table if not exists {s}.throttles (key text primary key, until_at double precision not null);
  end if;
end
$setup$;

-- 3. The check of step 1 again: false here is an error.
select to_regclass('{s}.limits') is not null and to_regclass('{s}.throttles') is not null as ready;
