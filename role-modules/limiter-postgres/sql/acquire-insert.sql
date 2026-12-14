with throttle_row as (
  insert into {s}.throttles (key, until_at) values ($4, 0) on conflict (key) do nothing)
insert into {s}.limits (key, tokens, at, bucket, bucket_seen, rate, rate_seen)
select key, coalesce(bucket, 0), (extract(epoch from clock_timestamp()) * 1000)::float8, bucket, 0, rate, 0
from unnest($1::text[], $2::float8[], $3::float8[]) as w(key, bucket, rate) order by key collate "C"
on conflict (key) do nothing
