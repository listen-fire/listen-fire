# limiter=@lf/postgres

The limiter role kept in Postgres, as a WebAssembly module written in Rust. Every host that shares the database shares one count of calls and held places.

- It exports `lf:module/limiter@0.1.0`: one slot request in, one answer out ([the limiter slot's methods](../../docs/contracts/limiter-slot.md)).
- It speaks Postgres through tokio-postgres, over byte connections listen-fire lends it (`lf:module/net@0.1.0`). listen-fire lends a connection only to the host and port its `url` setting gives.
- A declared rate (`calls` per `perMs`) is a token bucket, sized as every limiter sizes it: 95% of `calls` usable, a bucket of the limit's `burst` or a quarter of that, the rest refilled evenly over each `perMs`.

## Adding it

Add it, then connect it with the Postgres address every worker shares. Its settings are below.

```
listen-fire add limiter=@lf/postgres
listen-fire connect limiter=@lf/postgres
```

Then name it in `lf.yaml`: `core: { limiter: "@lf/postgres" }`.

## Settings

- `url` (secret): `postgres://user:password@host:port/database?sslmode=…`. One host, one port (5432 when none is given).
- `schema` (optional): the schema holding the limiter's tables, created when the module opens. Default `lf_postgres_limiter`.
- `database_timeout_ms` (optional): how long the database may take, in all, to answer one request, in whole milliseconds from 1000 to 25000. Default 12000. Past it the call is refused, never granted (below).

## When the database does not answer

A request's work in the database (opening a connection, setting the schema up, counting) is bounded as a whole by `database_timeout_ms`. When the bound passes, or the connection is cut, the module refuses the call as `transport`, which may be tried again: `the database: did not answer within 12000 ms`. It never grants a call it could not count, so a database that falls silent stops the calls it guards instead of letting them through.

The default is under the 30 s listen-fire gives a limiter call, and above the 10 s a statement may run (`statement_timeout`), so a statement the server cuts is still the server's refusal. A call whose statement the module gave up on may already have been counted: a permit it was granted is lost, and lapses after its `holdMs`.

## One call at a time

listen-fire sends a kept limiter one call at a time: each acquire, release and throttle of a process goes through one calling thread, which waits for the answer before it sends the next. The module keeps one connection to the database, opened by the first call that needs it and kept across calls. A call that loses it (the server ended the session, or listen-fire closed it after a call ran past its time limit) fails, and the next call opens a new one; a call the server refused, as a statement past its time limit is, keeps it.

A call that arrives while another is in flight is answered at once, without waiting, with a `module_error` that may be tried again: `limiter=@lf/postgres serves one call at a time, and another call is in flight`. listen-fire never sends one; the answer is a guard.

The connection sets two limits of its own, before its first statement:

- `statement_timeout` of 10 s: a statement that runs longer fails the call.
- `lock_timeout` of 500 ms: an acquire that waits longer for a row another session holds is refused, and asked again about half a second later.

A release or a throttle waits for a held row as long as its statement may run, 10 s, not 500 ms: each is rare beside an acquire, and losing one costs more than waiting. If even that wait runs out, the call fails, and what is lost is:

- a lost throttle: the vendor's hold is not recorded, so every worker goes on calling a vendor that asked for a pause, until the vendor refuses again and the next throttle lands;
- a lost release: the permit's place stays held until its `holdMs` lapses, so a concurrency limit admits one fewer call until then.

## What it stores

Two tables in the schema, created the first time a host opens it, under the advisory lock `lf-postgres-limiter:{schema}`. Once both exist, opening runs no `create` or `alter`.

The tables are created in one statement (a `do` block), so the server takes the lock, creates the tables and lets the lock go without waiting on the host between steps. A worker stopped part way through, by a debugger or a paused machine, holds up no other worker's setup. A worker that waits more than 9 s for another worker's setup fails its call with `setting the schema up: another worker was setting it up, and held it past this module's 9 s wait for it (SQLSTATE 55P03)`; its next call tries again.

Opening checks each table's columns as well as its name. A schema that already holds a `limits` or a `throttles` with other columns, or a view of that name, is refused, and so `connect` fails: `the schema's limits is not this module's table: name another schema in the schema setting, or drop that limits (this module's has the columns …)`. Name another schema, or drop that table.

An operator who drops the tables, or a column of them, under a running worker: the call that meets the change fails (`SQLSTATE 42P01` for a table, `42703` for a column), and that worker's next call sets the schema up again. Dropped tables are created again; a table left with other columns is refused as above.

- `limits`: one row per limit a call counted in (the limit's key, as listen-fire names it: a module, a scope and a value). The row holds the bucket's tokens and the instant they were reckoned at, the bucket and refill rate it was last sent and when, and the live permits of a concurrency limit, each with the instant it lapses.
- `throttles`: one row per throttled key, with the instant calls may start again. A row stays, at a past instant, once its throttle has passed: an acquire on the key reads it, and each rate bucket it names then holds at most `1 + rate × (now − until)` tokens, so calls resume at the steady rate rather than a full bucket at once.

Instants are milliseconds by the database's clock. A host sends a hold as how long (`forMs`), which the throttle statement adds to the database's clock, and a refusal answers how long until it is worth asking again (`retryAfterMs`), reckoned from the clock the acquire statement read. So a host whose clock is off the database's holds and waits as long as one whose clock is right. Nothing is deleted: a row stays as long as the schema.

What crosses the wire is a length of time in whole milliseconds. A throttle for 30 seconds, as listen-fire sends it (the URL left out):

```json
{"protocolVersion":"2","method":"limiter.throttle","cacheScopeId":"<slot>","params":{"key":"@acme/crm|throttle|alice","forMs":30000},"settings":{"schema":"lf_postgres_limiter","url":"…"},"hostRelease":"0.18.0"}
```

and a refusal of an acquire whose bucket holds its next token 421 ms on:

```json
{"ok":true,"result":{"granted":false,"retryAfterMs":421}}
```

To end a hold by hand, before the vendor's wait is over, delete its row: `delete from lf_postgres_limiter.throttles where key = '@acme/crm|throttle|alice';` (with the `schema` setting's name in place of `lf_postgres_limiter`, if it is set). The key is the module's name, `|throttle|`, and the credential or install the hold fell on. Every worker's next acquire on the key is granted from the bucket as it stands. With the row gone, nothing caps the bucket after the hold, so a full bucket can go at once.

The tables of the Node limiter that came before it (`buckets`, `calls` and `permits`) are left where they are, unread and unchanged. Its `throttles` table has the same shape and is kept. Once every worker runs this module, an operator may drop the three: `drop table lf_postgres_limiter.buckets, lf_postgres_limiter.calls, lf_postgres_limiter.permits;` (with the `schema` setting's name in place of `lf_postgres_limiter`, if it is set). The module's own `limits` and `throttles` are in the same schema, so the schema is not dropped. The Node limiter's counts do not carry over: it counted a rolling window in `calls`, and this module counts a bucket in `limits`; the two share only `throttles` ([the fleet notes](../../docs/contracts/limiter-slot.md#running-a-fleet-on-it)).

The statements are in `sql/`, as a trial ran them against Postgres 16, with the cap after a vendor's hold added since; the module's tests fail if its own texts differ from those files.

`sslmode` in the URL is read as listen-fire's Postgres store reads it (one rule for both addresses: no `sslmode` reads as `verify-full`; every mode but `disable` requires TLS and checks the certificate's chain and host name; any other value is refused by name). What each did in the Node limiter (pg 8.12):

| In the URL | On the wire | The server's certificate | Beside the Node limiter |
|---|---|---|---|
| no `sslmode` | read as `sslmode=verify-full`: TLS; a server that does not offer it is refused | checked in full | differs: Node used plain text |
| `sslmode=disable` | plain text | | same |
| `sslmode=prefer` | TLS; a server that does not offer it is refused | checked in full | same |
| `sslmode=require` | TLS; a server that does not offer it is refused | checked in full | same |
| `sslmode=verify-ca` | TLS; a server that does not offer it is refused | checked in full | same |
| `sslmode=verify-full` | TLS; a server that does not offer it is refused | checked in full | same |
| `sslmode=no-verify` | nothing: the settings are refused, the refusal listing the five values read | | differs: Node used TLS without the check |
| `sslmode=allow` | nothing: refused as `no-verify` is | | differs: Node used TLS, checked in full |
| any other `sslmode` value | nothing: refused as `no-verify` is | | differs: Node used TLS, checked in full |
| `ssl=true` | nothing: the settings are refused, the refusal naming the option `ssl` | | differs: Node used TLS, checked in full |

Plain text is sent only when `sslmode` is `disable`, written plainly or percent encoded (`%73slmode=%64isable` is read as `sslmode=disable`, as the driver reads it): a password is never sent in plain text unless the URL says so. A database without TLS needs `?sslmode=disable`.

A URL that gives `sslmode` twice takes the last, as the Node limiter's parser did.

"Checked in full" means listen-fire checks the certificate against the URL's host and against the web's certificate authorities, or against the file the install field `lf_tls_roots` names. The URL's `sslrootcert`, `sslcert`, `sslkey` and `hostaddr` are refused by name.

The URL begins with `postgres://` or `postgresql://`; any other is refused. A refusal of the settings is a fixed text, or names one of the options this module refuses on purpose (`sslrootcert`, `sslcert`, `sslkey`, `hostaddr`, `ssl`) or a count; any other option is refused as "an option this module does not read", and a URL whose first `@` comes after its first `/` or `?` is refused; none quotes the URL. An error from the driver is said by its kind and, for a statement the server refused, its SQLSTATE; the driver's and the server's own texts are not passed on. What listen-fire said about a connection is kept, with the database's host and port taken out.

## Running the kit's test run

```
listen-fire modules test role-modules/limiter-postgres --setting url=postgres://user:password@127.0.0.1:5432/lf_kit?sslmode=disable
```

The database is one you start for the run and throw away: the run opens its own connections to it, cuts and silences them, and leaves its rows behind (every key it uses is new for the run). The address is never in the package's `lf.kit` block; the run refuses a block that gives one. Without `--setting url=…` it judges the cases that need no database, names the rest as not judged, and ends with exit 2, which is no verdict on the module.

## Building

```
corepack pnpm --filter @lf/postgres-limiter-module build:component
```

It builds `dist/limiter-postgres.wasm` for `wasm32-wasip2`, in a `target` folder beside this file. The crate is its own Cargo workspace, built against the kit's `limiter-component` world, whose monotonic clock times the bound on the database. Its statements against `sql/`, the sizing of a bucket, its reading of requests, settings and answers, its keeping of its one connection, its answer to a second call while one is in flight, and its reduction of errors are tested on the host, against a server played over a pipe:

```
corepack pnpm --filter @lf/postgres-limiter-module test
```

That is `cargo test --locked --lib` in this folder.

## Copies of listen-fire's files

The module reads four things that listen-fire's main repository owns. Each is a copy in this folder, so the folder builds and tests on its own, in a repository of its own too. A test in listen-fire's main repository (`scripts/module-export/move-module.test.mjs`) fails by name when a copy differs from its original:

- `wit/`: the kit's WIT, `packages/module-kit/wit` (its `limiter-component` world).
- `testdata/limiter-acquire-request.json`: `packages/engine-contracts/conformance/limiter-acquire-request.json`, the bytes listen-fire sends for one acquire.
- `testdata/limiter-buckets.json`: `packages/engine-contracts/conformance/limiter-buckets.json`, the table every limiter sizes its buckets by.
- `testdata/postgres_sslmode_cases.json`: `crates/lf/testdata/postgres_sslmode_cases.json`, the rows listen-fire's own Postgres reader reads too.

Change the original in the main repository, then copy it here: the copies are never edited by hand.
