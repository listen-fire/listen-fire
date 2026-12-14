# limiter=@lf/postgres

The limiter role kept in Postgres, as a WebAssembly module written in Rust. Every host that shares the database shares one count of calls and held places.

- It exports `lf:module/limiter@0.1.0`: one slot request in, one answer out ([the limiter slot's methods](../../docs/contracts/limiter-slot.md)).
- It speaks Postgres through tokio-postgres, over byte connections listen-fire lends it (`lf:module/net@0.1.0`). listen-fire lends a connection only to the host and port its `url` setting gives.
- Its schema, tables, statements and advisory lock are those of the Node limiter it replaces (`modules/postgres-limiter`). A fleet that runs both during an upgrade shares one count.

## Settings

- `url` (secret): `postgres://user:password@host:port/database?sslmode=…`. One host, one port (5432 when none is given).
- `schema` (optional): the schema holding the limiter's tables, created when the module opens. Default `lf_postgres_limiter`.

`sslmode` in the URL:

| `sslmode` | TLS | The server's certificate |
|---|---|---|
| `disable` | never | |
| `prefer`, or none | when the server offers it | checked in full by listen-fire when TLS is used |
| `require`, `verify-ca`, `verify-full` | always | checked in full by listen-fire, against the URL's host |

The certificate is checked against the web's certificate authorities, or against the file the install field `lf_tls_roots` names. The URL's `sslrootcert`, `sslcert`, `sslkey` and `hostaddr` are refused by name.

No answer of the module holds a setting's value. An error from the driver or from listen-fire is reduced to its kind, the database's address taken out.

## Building

```
node role-modules/limiter-postgres/build.mjs
```

It builds `limiter-postgres.wasm` beside this file, for `wasm32-wasip2`, in the repository's `target` folder. The crate is its own Cargo workspace. Its decision and its reading of settings are tested on the host:

```
cargo test --locked --manifest-path role-modules/limiter-postgres/Cargo.toml --target-dir target --lib
```
