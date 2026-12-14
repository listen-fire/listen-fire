-- 0. Every new connection, once.
set statement_timeout = '10s';
set lock_timeout = '{lock_timeout}';

-- 1. The check, outside any transaction. True: setup ends here, with no DDL and no lock.
select to_regclass('{s}.limits') is not null and to_regclass('{s}.throttles') is not null as ready;

-- 2. Only when the check is false: one transaction, under the advisory lock the Node limiter takes too.
begin;
set local lock_timeout = '10s';               -- setup may wait for another host's setup
select pg_advisory_xact_lock(hashtext($1));   -- $1 = 'lf-postgres-limiter:' || schema
-- The check again, read from the catalog tables: a host that set up while this one waited is seen here.
-- (to_regclass and "if not exists" can answer from this session's cache, which still says "absent".)
select count(*) = 2 as ready from pg_class c join pg_namespace n on n.oid = c.relnamespace
 where n.nspname = $2 and c.relname in ('limits', 'throttles') and c.relkind = 'r';   -- $2 = schema
-- True: commit, done. False:
create schema if not exists {s};
create table if not exists {s}.limits (key text primary key, tokens float8 not null, at float8 not null,
  bucket float8, bucket_seen float8, rate float8, rate_seen float8, held jsonb not null default '{}');
create table if not exists {s}.throttles (key text primary key, until_at double precision not null);
commit;
