# @lf/limiter-postgres

## 0.1.0

- The limiter role kept in Postgres: `limiter=@lf/postgres`. First released with listen-fire 0.18.0, as an installed module written in Rust. Every host that shares the database shares one count of calls and held places.
- Settings: `url` (secret), `schema` (default `lf_postgres_limiter`) and `database_timeout_ms` (default 12000: past it a call is refused, never granted). It declares the `connect` capability and reaches only the host and port its `url` names, over byte connections listen-fire lends it.
- A declared rate is a token bucket sized as every limiter sizes it. It serves one call at a time and keeps one connection to the database.
