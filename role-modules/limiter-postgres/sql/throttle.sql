insert into {s}.throttles (key, until_at) values ($1, $2)
on conflict (key) do update set until_at = greatest({s}.throttles.until_at, excluded.until_at)
