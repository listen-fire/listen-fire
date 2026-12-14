-- 0. Every new connection, once.
set statement_timeout = '10s';
set lock_timeout = '{lock_timeout}';

-- 1. The check, outside any transaction: each of the two tables the schema holds, with its columns.
-- Both there, each with this module's columns: setup ends here, with no DDL and no lock. Either
-- there with other columns, or not a table: refused, naming it. $1 = the bare schema.
select c.relname::text as name, c.relkind = 'r' as is_table,
  string_agg(a.attname || ' ' || format_type(a.atttypid, a.atttypmod), ', ' order by a.attnum) as columns
from pg_class c join pg_namespace n on n.oid = c.relnamespace
  left join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
where n.nspname = $1 and c.relname in ('limits', 'throttles')
group by c.relname, c.relkind;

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

-- 3. The check of step 1 again: a table still missing here is an error.
select c.relname::text as name, c.relkind = 'r' as is_table,
  string_agg(a.attname || ' ' || format_type(a.atttypid, a.atttypmod), ', ' order by a.attnum) as columns
from pg_class c join pg_namespace n on n.oid = c.relnamespace
  left join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
where n.nspname = $1 and c.relname in ('limits', 'throttles')
group by c.relname, c.relkind;
