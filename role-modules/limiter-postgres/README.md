# limiter=@lf/postgres

The limiter role kept in Postgres, as a WebAssembly module written in Rust. Every host that shares the database shares one count of calls and held places.

- It exports `lf:module/limiter@0.1.0`: one slot request in, one answer out ([the limiter slot's methods](../../docs/contracts/limiter-slot.md)).
- It speaks Postgres through tokio-postgres, over byte connections listen-fire lends it (`lf:module/net@0.1.0`). listen-fire lends a connection only to the host and port its `url` setting gives.
- Its schema, tables, statements and advisory lock are those of the Node limiter it replaces (`modules/postgres-limiter`). A fleet that runs both during an upgrade shares one count.

## Settings

- `url` (secret): `postgres://user:password@host:port/database?sslmode=…`. One host, one port (5432 when none is given).
- `schema` (optional): the schema holding the limiter's tables, created when the module opens. Default `lf_postgres_limiter`.

`sslmode` in the URL, and what each did in the Node limiter (`modules/postgres-limiter`, pg 8.12):

| In the URL | On the wire | The server's certificate | Beside the Node limiter |
|---|---|---|---|
| no `sslmode` | TLS when the server offers it, plain text when it does not | checked in full when TLS is used | differs: Node used plain text |
| `sslmode=disable` | plain text | | same |
| `sslmode=prefer` | TLS; a server that does not offer it is refused | checked in full | same |
| `sslmode=require` | TLS; a server that does not offer it is refused | checked in full | same |
| `sslmode=verify-ca` | TLS; a server that does not offer it is refused | checked in full | same |
| `sslmode=verify-full` | TLS; a server that does not offer it is refused | checked in full | same |
| `sslmode=no-verify` | nothing: the settings are refused, the refusal listing the five values read | | differs: Node used TLS without the check |
| `sslmode=allow` | nothing: refused as `no-verify` is | | differs: Node used TLS, checked in full |
| any other `sslmode` value | nothing: refused as `no-verify` is | | differs: Node used TLS, checked in full |
| `ssl=true` | nothing: the settings are refused, the refusal naming the option `ssl` | | differs: Node used TLS, checked in full |

A URL that gives `sslmode` twice takes the last, as the Node limiter's parser did.

"Checked in full" means listen-fire checks the certificate against the URL's host and against the web's certificate authorities, or against the file the install field `lf_tls_roots` names. The URL's `sslrootcert`, `sslcert`, `sslkey` and `hostaddr` are refused by name.

The URL begins with `postgres://` or `postgresql://`; any other is refused. A refusal of the settings is a fixed text, or names one of the options this module refuses on purpose (`sslrootcert`, `sslcert`, `sslkey`, `hostaddr`, `ssl`) or a count; any other option is refused as "an option this module does not read", and a URL whose first `@` comes after its first `/` or `?` is refused; none quotes the URL. An error from the driver is said by its kind and, for a statement the server refused, its SQLSTATE; the driver's and the server's own texts are not passed on. What listen-fire said about a connection is kept, with the database's host and port taken out.

## Building

```
node role-modules/limiter-postgres/build.mjs
```

It builds `limiter-postgres.wasm` beside this file, for `wasm32-wasip2`, in the repository's `target` folder. The crate is its own Cargo workspace. Its decision, its reading of settings, its pool's bookkeeping and its reduction of errors are tested on the host:

```
cargo test --locked --manifest-path role-modules/limiter-postgres/Cargo.toml --target-dir target --lib
```
