insert into {s}.throttles (key, until_at) values ($1, (extract(epoch from clock_timestamp()) * 1000)::float8 + $2)
on conflict (key) do update set until_at = greatest({s}.throttles.until_at, excluded.until_at)
