# The lent connection

A limiter that keeps its counts in Postgres has to reach the database. A module built as a WebAssembly file has no network of its own, so listen-fire lends it byte connections to the one address you gave it. This page says what a module declares to be lent them, what it is given, which addresses it may reach, how TLS works, what each refusal says, what the limits are and when listen-fire closes a connection.

This page carries no version number of its own. It describes `listen-fire` from the release that ships it. [A module that fills a role](role-modules.md) says what a role module is.

- **Who reads this:** the author of a module that fills a role and needs a connection, and an operator who connects such a module.
- **Only a module that fills a role is lent connections.** An adapter or a plugin that declares `connect` is refused when it is added.
- **A connection reaches only an address in the module's settings.** listen-fire compares the address the module asks for with the addresses the settings give, as text, and refuses any other before it looks anything up.

## What a module declares

A module says it opens connections in its `package.json`:

```json
{ "name": "@lf/postgres-limiter-module", "lf": { "name": "@lf/postgres", "role": "limiter", "component": "dist/limiter-postgres.wasm", "capabilities": ["connect"] } }
```

- Absent, or without `connect`, means the module is lent no connection. The file then imports no `lf:module/net`, and a file that does is refused when it is added (`MODULE_CAPABILITIES_MISMATCH`).
- A module that declares `connect` and fills no role is refused: `{written} declares the capability connect, which listen-fire lends only to a module that fills a role.` (`MODULE_CAPABILITY_NOT_LENT`).
- The package and the file must agree: what the file imports is what `lf.capabilities` lists. [A module that fills a role](role-modules.md#the-three-checks) says where this is checked.
- `listen-fire add` and `modules publish` print `It may open connections, only to addresses you give it in its settings.` (`add`) or `It may open connections, only to addresses its operator gives in its settings.` (`modules publish`) for such a module.

## What the module is given

```wit
interface net {
  resource connection {
    /// Every byte is written before it answers.
    write: async func(bytes: list<u8>) -> result<_, string>;
    /// 1 to 65536 bytes at most; an empty list means the peer closed.
    read: async func(max: u32) -> result<list<u8>, string>;
    /// The host upgrades this connection to TLS and checks the server's
    /// certificate against `server-name`, with roots the host chose.
    start-tls: async func(server-name: string) -> result<_, string>;
  }
  /// Refused unless host and port are an address in the module's settings.
  connect: async func(host: string, port: u16) -> result<connection, string>;
}
```

- The file is `packages/module-kit/wit/module.wit`. The world `limiter-component` imports `host`, `net` and a monotonic clock (`wasi:clocks/monotonic-clock@0.3.0`), which only counts forward and lets a limiter bound the time its database takes.
- Every function answers an error as text. The refusals are listed [below](#what-each-refusal-says).
- A module speaks the database's protocol over `write` and `read` itself. `limiter=@lf/postgres` uses tokio-postgres for that.
- A connection is two halves. A read can wait for the server while a write goes, which a database driver needs.

## Which addresses

An address comes from a setting the module marks as one in its manifest answer:

```json
{ "name": "url", "label": "the Postgres URL", "secret": true, "address": { "defaultPort": 5432 } }
```

- The setting's value is read as a URL. Its host and its port are the address. The port is `defaultPort` when the URL names none. The user, the password, the path and the query are not read.
  - `postgres://app:pw@db.example.com/limits` gives `db.example.com` port 5432.
  - `postgres://app:pw@[::1]:6543/limits` gives `::1` port 6543.
  - `tcp://127.0.0.1:9` gives `127.0.0.1` port 9.
- A setting left empty, or not given, gives no address. Then every `connect` is refused.
- A value that is not a URL with a host is refused when `listen-fire connect` or `check` reads it: `{written}: the setting "{name}" gives the address it connects to, but its value is not a URL with a host (scheme://host[:port]/…). The value is not shown.` (`ADDRESS_SETTING_INVALID`).
- A scheme that has a port of its own (`https`, `http`, `ftp`) is refused, because the URL reader drops a port equal to the scheme's, so a port written there cannot be told from none: `{written}: the setting "{name}" gives the address it connects to, but its scheme has a port of its own, which the address would not keep as written: write it as tcp://host:port, or in the module's own scheme. The value is not shown.` (`ADDRESS_SETTING_INVALID`).
- A refusal names the setting and never its value, because the value holds a password.
- **The comparison.** `connect(host, port)` is allowed when `port` equals an address's port and `host` equals its host, as text, with ASCII upper and lower case alike and one pair of square brackets taken off an IPv6 host (`[::1]` and `::1` are one). Nothing is looked up for the comparison.
  - With the address `db.example.com`, a module that asks for `db.example.com` is allowed, and one that asks for `10.0.0.5` is refused even when the name resolves to it: `10.0.0.5:5432 is not an address in this module's settings`.
  - The name is looked up only after it passed the comparison.
- `check` reads every address setting and `lf_tls_roots`, and opens no connection.

## TLS

The module asks the host to upgrade a connection with `start-tls(server-name)`. The host runs the handshake and checks the server's certificate against `server-name`. The module never sees a certificate or a key.

- **Roots.** The certificate must chain to the web's certificate authorities that listen-fire bundles. When the install has the field `lf_tls_roots`, only the certificates in that file are roots instead. The field is a path to a PEM file, relative to the project folder or absolute. Give it with `listen-fire connect limiter=@lf/postgres --setting lf_tls_roots=certs/db-ca.pem`.
- A file that cannot be used is refused when it is read: `{written}: lf_tls_roots names {path}, which {why}` (`TLS_ROOTS_INVALID`), where `{why}` is `cannot be read: {io error}`, `holds no certificate`, or `holds a certificate that cannot be read: {error}`.
- **`lf_tls_roots` is listen-fire's.** It is never sent to the module as a setting, and a module that declares a setting of that name in any case is refused: `module "{module}" declares a setting named lf_tls_roots, which listen-fire keeps for itself`.
- **The name checked is the module's.** The host checks against the `server-name` the module gives, not against the address in the settings. `limiter=@lf/postgres` gives the URL's host.
- A handshake takes at most 10 seconds. A connection whose handshake failed is closed.
- **`sslmode`.** An address's `sslmode` is read one way, for the store built into listen-fire (`store=@builtin/postgres`) and for `limiter=@lf/postgres`: no `sslmode` reads as `verify-full`; `prefer`, `require`, `verify-ca` and `verify-full` all require TLS and check the certificate's chain and host name; plain text is sent only when the address says `sslmode=disable`; any other value is refused by name. A database without TLS needs `?sslmode=disable`. The limiter refuses `sslrootcert`: its roots are the install field `lf_tls_roots`, and the store's address takes `sslrootcert=/path/ca.pem` instead. Its README has the table.

## What each refusal says

A function answers its error as text. A host, a server name or an error text that came from outside is shown with control characters written as `\u{…}` and cut at 120 characters with `…`.

| When | Text |
|---|---|
| a host or server name is empty or longer than 253 bytes | `a host is 1 to 253 bytes; this one is {n}` |
| the address is not in the settings | `{host}:{port} is not an address in this module's settings` |
| the module is lent no connections: an adapter or a plugin | `listen-fire lends connections only to a module that fills a role` |
| the module is lent no connections: a command that does not open them (`check`, the read of the module's manifest, `modules show`, `modules publish`, `add`) | `this command lends no connections` |
| 16 are open | `this module holds 16 connections, the most one module may` |
| 4 are opening | `this module is opening 4 connections already, the most one module may at once` |
| 8 name lookups are under way in the process | `{host}:{port}: listen-fire is looking up 8 names already, the most it does at once` |
| the connect failed | `{host}:{port}: {the error}` |
| the connect took longer than 10 seconds | `{host}:{port} did not accept a connection within 10 s` |
| a write of no bytes or more than 1,048,576 | `a write is 1 to 1048576 bytes; this one is {n}` |
| a read of 0 bytes or more than 65,536 | `a read asks for 1 to 65536 bytes; this one asks for {n}` |
| a second read while one waits | `a read is already waiting on this connection` |
| a second write while one is under way | `a write is already under way on this connection` |
| TLS started twice | `this connection already uses TLS` |
| TLS started while a read or a write is under way | `TLS can start only while no read or write is under way on this connection` |
| TLS started on a connection whose handshake is under way | `TLS is starting on this connection` |
| any use of a connection whose handshake failed | `TLS did not start on this connection, so it is closed` |
| the handshake failed | `TLS with {server-name}: {the error}` |
| the handshake took longer than 10 seconds | `TLS with {server-name} did not finish within 10 s` |
| a connection listen-fire closed (below) | `this connection was closed by listen-fire: a call passed its time limit`, `this connection was closed by listen-fire: the module's copy trapped`, or `this connection was closed by listen-fire: the module was unloaded` |
| an instance that has opened every connection number it has | `this instance has opened every connection number it has` |

## The limits

| Limit | Value |
|---|---|
| Connections one module holds open | 16 |
| Connections one module is opening at once (a name lookup, a connect, a TLS handshake) | 4 |
| Connections opening at once in the whole process, all modules | 8 |
| Name lookups under way in the process | 8 |
| A connect, from the lookup to an open socket | 10 seconds |
| A TLS handshake | 10 seconds |
| One `write` | 1 to 1,048,576 bytes |
| One `read`'s `max` | 1 to 65,536 |
| A host or a server name | 1 to 253 bytes |
| Reads waiting on one connection | 1 |
| Writes under way on one connection | 1 |

- **Every size is checked first**, before any lookup, count or lock. A write of 2 MiB is refused without being written.
- So one module holds at most 16 sockets, and the host holds at most about 17 MiB of buffers for it (16 times a 65,536 byte read plus a 1,048,576 byte write), and the sockets' own TLS state.

## When listen-fire closes a connection

listen-fire closes a connection in these cases, and a read or a write waiting on it answers the text above.

- **A call passes its time limit.** A call of a role module has 30 seconds (the limiter role). When it passes them, the instance takes no new call. Once no other call on it is still running, the instance ends, and listen-fire closes every connection of it, not only the one the call used, because a kept connection belongs to no call. The next call starts a fresh instance, which opens a new connection when it wants one.
- **The instance ends.** A trap, a spin that the time limit stops, or the module being unloaded closes every connection of the instance. After a trap or a spin, the next call starts a fresh instance.
- **The module lets a connection go.** The host closes the socket when the module drops its end.
- **The module is unloaded.** That happens when the process replaces the limiter, and when a command that started the module ends (`listen-fire connect` opens it once and drops it).
- **The process ends.** The operating system closes the sockets.
- A connection is not tied to the call that opened it. A module that keeps one across calls, as `limiter=@lf/postgres` does, keeps it until one of the cases above.

## Changes

- **Unreleased** (listen-fire 0.18): the page is new. A module that fills the limiter role may declare `connect` and is lent `lf:module/net@0.1.0`. A manifest's setting may declare `address`. The install field `lf_tls_roots` is added.
