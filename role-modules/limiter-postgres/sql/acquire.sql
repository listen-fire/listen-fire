with want as (
  select * from unnest($1::text[], $2::float8[], $3::float8[], $4::float8[], $9::float8[]) as w(key, bucket, rate, concurrent, per)),
locked as (
  select key, tokens, at, bucket, bucket_seen, rate, rate_seen, held from {s}.limits
  where key = any($1::text[]) order by key collate "C" for update),
clock as (
  select (extract(epoch from clock_timestamp()) * 1000)::float8 as t
  from (select count(*) from locked) after_locks),
throttle as (
  select th.until_at from {s}.throttles th, clock where th.key = $6 for share of th),
state as (
  select w.key, w.concurrent, c.t, greatest(l.at, c.t) as ts, r.bucket, r.bucket_seen, r.rate, r.rate_seen,
         least(r.bucket, f.base + r.rate * greatest(0, c.t - f.since)) as tokens,
         least($5::float8, r.bucket) as need,
         h.live, h.live_count, h.soonest
  from want w join locked l using (key) cross join clock c
  -- A smaller bucket or rate that another release of the module sent within the last window stands.
  cross join lateral (select
      l.bucket < w.bucket and c.t - l.bucket_seen < w.per as keep_bucket,
      l.rate < w.rate and c.t - l.rate_seen < w.per as keep_rate) k
  cross join lateral (select
      case when w.rate is null then null when k.keep_bucket then l.bucket else w.bucket end as bucket,
      case when k.keep_bucket then l.bucket_seen else c.t end as bucket_seen,
      case when w.rate is null then null when k.keep_rate then l.rate else w.rate end as rate,
      case when k.keep_rate then l.rate_seen else c.t end as rate_seen) r
  cross join lateral (select coalesce(jsonb_object_agg(p, v), '{}') as live, count(*) as live_count, min(v::float8) as soonest
      from jsonb_each(l.held) e(p, v) where v::float8 > c.t) h
  -- After a hold that ended since the last grant: at most one token, refilled from the hold's end.
  cross join lateral (select (select until_at from throttle) as until_at) th
  cross join lateral (select
      case when th.until_at > l.at and th.until_at <= c.t then least(1, l.tokens) else l.tokens end as base,
      case when th.until_at > l.at and th.until_at <= c.t then th.until_at else l.at end as since) f),
verdict as (
  select (select count(*) from locked) < cardinality($1::text[]) or not exists (select from throttle) as missing,
         greatest(
           (select max(case when tokens < need then ts + (need - tokens) / rate end) from state),
           (select max(case when live_count >= concurrent then least(soonest, t + 1000) end) from state),
           (select until_at from throttle, clock where until_at > clock.t)) as retry_at),
taken as (
  update {s}.limits l set
    tokens = coalesce(s.tokens - s.need, l.tokens),
    at     = case when s.rate is null then l.at else s.ts end,
    bucket = s.bucket, bucket_seen = s.bucket_seen,
    rate   = s.rate,   rate_seen   = s.rate_seen,
    held   = case when s.concurrent is null then l.held else s.live || jsonb_build_object($7::text, s.t + $8::float8) end
  from state s, verdict v
  where l.key = s.key and v.retry_at is null and not v.missing)
select v.retry_at, v.missing, (select t from clock) as now from verdict v
