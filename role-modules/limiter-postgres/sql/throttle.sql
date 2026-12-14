insert into {s}.throttles (key, until_at)
select $1, (extract(epoch from clock_timestamp()) * 1000)::float8 + $2 from (select set_config('lock_timeout', '0', true)) wait
on conflict (key) do update set until_at = greatest({s}.throttles.until_at, excluded.until_at)
