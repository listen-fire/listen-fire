# Module files

A program takes a PDF that arrived on WhatsApp and attaches it to a record in Attio. The module for Attio reads the PDF and uploads it in chunks, and the module for WhatsApp is asked for the bytes once. This page says which calls a module may move files in, which files a call may read, what the limits are, what a module sees when one is met, and how listen-fire deletes the files it stored when nothing uses them any more.

This page carries no version number of its own. It describes `listen-fire` from the release that ships it, for a module built with a module kit from the same release. [Writing a module](../writing-a-module.md#move-files) is the author's side. The adapter protocol describes [`resolveFileRef`](adapter-protocol.md#files) and the files slot is in [files-slot.md](files-slot.md).

- **Who reads this:** an operator running `listen-fire`, and anyone building another host for components.
- **Only a module built as a WebAssembly component moves files.** It declares `"files"` in `lf.capabilities`. `listen-fire` runs it, and so does a Node product that loads it with `@listen-fire/module-kit` and passes a file store (see [A Node host](#a-node-host)). A module served as a Node process cannot read or store files in this release.
- **A failure of the file store tells the module no host path and no database address.** It reaches the module as `the file store failed while storing a file`, `the file store failed while opening a file` or `the file store failed while taking back a file`, or, for a file that is not there, as `the file store failed: no stored document {handle}`. The full text, with the path, goes to the operator's standard error.

## Which calls can read and store files

A call can read and store files when it is made inside a run, to a module that declares `files`, with one of these methods: `resolveEntity`, `getFieldValue`, `getRelated`, `iterateRelated`, `iterateRelatedPage`, `readRecord`, `createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`, `invokeFieldFunction`, `invokePlugin`, `resolveFileRef`.

- A call made while an arrival is judged is refused: `files are not lent while an arrival is judged`.
- A call made by a command, and a call of any other method (`describe`, `listEntryPoints`, `poll` and the rest), can read and store none: `files are not lent to a "{method}" call`.
- A module that fills a role can read and store none. A role module that declares `files` is refused when it is installed, published or loaded.
- `listen-fire modules test` runs its programs through a real `listen-fire run`, so its calls can read and store files like any run's.

## Which files a call may read

Today, a call may read a file value that is in its own arguments or that it stored itself. listen-fire checks that the file belongs to the call's tenant (the team a run belongs to; a project on SQLite has one tenant, `local`). It does not check which run stored it.

- Passing a file value to a module gives that module the file.
- A file value of the same tenant that reaches a call's arguments, by any road, is readable by that call, whichever run stored it: a file stored by another run, and a file shaped value a program wrote into a plain field.
- A value that names another tenant's file, a path outside the store, or a file an adapter holds is refused by the store's own text, for example `the file lf-files:movement-files/other/ab/x.pdf is not a stored document of this project`. A file that does not exist reads `the file store failed: no stored document {handle}`.
- A value that is not in the call's arguments and was not stored by the call is refused: `the file {file} is not in this call's arguments and was not stored by this call`.
- The maintainers of listen-fire intend to narrow this, so that runs that are not connected cannot share files unless a program writes the file somewhere both read. Until then, write a program as if any file of its tenant were readable by any module it hands a file to.

## One copy of a module serves every tenant that connects it

A module is loaded once and kept. Every tenant that connects a module uses the same running copy of it. That copy can read the files of all of them. Calls on one copy may run at once.

- A call's requests are counted against that call's limits. The host gives each call an id, and the module's `fetch` names the call a request belongs to. listen-fire takes that name off the request before it leaves.
- Each request a module sends counts against one call's limits. The module names that call in the request, so a module can make another call hit its limits: that call fails with `this call moved 1073741824 bytes of files, the most one call may`. A module that does this could already fail every call it serves.
- A request that names no call, or a call that is not running, counts against every call that is running on that copy. Calls to a role module are not told apart today, so several at once share the count.

## The limits

Every limit is a constant of `listen-fire`; no setting changes one. A limit that is met refuses the file or the call, and the module sees the text in the last column.

| What is counted | Limit | What the module sees |
|---|---|---|
| One file | 104,857,600 bytes (100 MB) | `the file "{name}" is over the limit of 104857600 bytes` |
| Files one call stores and reads | 200 | `this call stored 200 files, the most one call may` |
| Bytes one call stores, reads and sends | 1,073,741,824 (1 GiB) | `this call moved 1073741824 bytes of files, the most one call may` |
| Files one call holds open at once | 8 | `this call has 8 files open at once, the most one call may` |
| Bytes reserved by open streams, all calls of the host | 268,435,456 (256 MiB) | none: a stream that would pass it waits for another to end, until its call's time limit |
| Bytes reserved by open streams, one tenant | 134,217,728 (half of the host's) | none: its streams wait for its own to end |
| A tenant's stored files | 10 GiB, counted from the table of stored files | `this tenant's stored files would hold {bytes} bytes; it may hold {limit}` |
| A file through a files module | 16,777,216 bytes (16 MiB) | `the files module "{name}" takes a file of at most 16777216 bytes; this one is {n}` |
| A chunk | 65,536 bytes | none: a body is passed on in chunks of at most this size |
| A file's name, and its content type | 1,024 bytes and 255 bytes, no control character | `a file's name is at most 1024 bytes; this one is {n}` |
| A call's time | the project's `callTimeout`, 600 seconds unless `lf.yaml` sets another | `the file "{name}" was still being stored when this call's time limit of {s}s passed` |

- A stream reserves 131,072 of those bytes for as long as it is open, whether or not it moves.
- The host's budget is shared by every tenant: one tenant's large transfers can make another tenant's streams wait for them to end, up to the call's time limit. A tenant's own half is only a ceiling on what one tenant holds; it reserves nothing for the others.
- A file is declared to be `{declared}` bytes and the bytes that arrive are counted. Fewer than declared: `the file "{name}" was declared to be {declared} bytes, but {arrived} arrived`, with the count that arrived. More than declared: `the file "{name}" was declared to be {declared} bytes, but more arrived`, with no count.

## A Node host

A product that loads a component with `@listen-fire/module-kit` lends it the same `call-files` when it passes a file store. The product passes `fileStore` to `adapterInProcess`, or to `createEmbeddedHost` of `@listen-fire/embed`, which passes it on with `fileLimits`. A component that declares `files` is refused when it is created without one: `{package} declares files, and this host was given no file store (fileStore)`. `createEmbeddedHost` says it when the host is made, with the same text, for the first module it was given that declares files; the kit's own refusal is the one for a host built straight on `adapterInProcess`.

- **The store is the product's.** `ModuleFileStore` has three functions, and each call names the tenant: `store({ tenant, name, contentType, size?, body })` answers the stored file's value, `read({ tenant, file })` answers the bytes in chunks of at most 65,536 bytes, and `remove({ tenant, file })` takes back a file that `store` answered. A store that throws tells the module `the file store failed: {message}`. The kit's `memoryFileStore()` keeps files in memory, for a test.
- **`remove` is required.** A store that could not remove would keep, without a word, every file a put left half written. A store given without one is refused when the adapter is made.
- **A body that throws means nothing is stored.** The kit ends the body with an error when the module's stream breaks a limit, is not the size the module declared, or its call ended. The store must not keep a file whose body threw.
- **What the kit removes.** The kit calls `remove` for a file whose put did not end whole, as `listen-fire` does: one the kit refused after the store answered (a limit, a size not as declared, a store that stopped reading), and one the store answers after its call ended. A file put whole is kept, whether or not the call's answer names it, and whether or not the call then fails. A read stream the store answers after its call ended is closed.
- **A `remove` that fails changes nothing for the call.** The kit says it in the host's log: `the file "{name}" this call stored could not be removed: {message}`.
- **An answer of the wrong kind is the store failing.** The kit checks every answer where it arrives. A `store` that answers something other than a file value, a `read` that answers something other than an async iterable, and a chunk that is not bytes each end with `the file store failed: …`, which names what was answered and what was expected. A chunk of the wrong kind cuts the read short, as below. Whatever the store does, the call gives back its place among the call's streams and its bytes of the budget.
- **The calls, the readable files and the texts are those above.** The same methods are lent files, a call may read a file value in its own arguments or one it stored, and the refusal texts are the ones in the table. A file value another tenant owns reaches the store with this call's tenant, and the store refuses it.
- **Each limit is a default and an override.** The defaults are the numbers in the table above. `fileLimits` changes any of them: `fileBytes`, `filesPerCall`, `bytesPerCall`, `streamsPerCall`, `inFlightBytes`, `nameBytes` and `contentTypeBytes`, each a whole number above zero. A value that is not, or a name that is not one of these, is refused by name when the host is made. The budget of bytes in flight is one for the process for each value of `inFlightBytes`, so every call of every host in the process that names the same number reserves from the same budget.
- **A read the store cuts short fails the call.** The module's stream looks to it like the end of the file. A success the module then answers is not given: the call fails with `the file "{name}" was cut short while "{module}" read it: {why}`. A failure the module answers is treated as the table below says, with that same text after the module's own.
- **A vendor's file is not stored for the call.** `listen-fire` fetches a file a vendor owns and stores it in the run before a write. A Node host does not. The kit refuses a component's read of such a file before the store is asked: `this file is held by "{adapterType}", not by this host's file store, so a call cannot read it here`. In the embedded host the write that carries such a file fails, and its error names the file.
- **A module served as a process still gets a link,** as above.

Where a Node host differs from `listen-fire`, one line each:

- A guessed file the kit refuses is written with its keys in the order the module sent them; `listen-fire` sorts them.
- A `put` still waiting when the call's time limit passes is answered `this call has ended`, not the text with the number of seconds.
- A store's refusal reaches the module as `the file store failed: {message}`; `listen-fire` says a store's refusal as it is, and any other failure by its kind only.
- A store that stops reading at the declared size is let finish; one that answers having read none of the body is refused: `the file store stopped reading "{name}" before its end`.
- The text after a cut names "the module", where `listen-fire` names the module by its package.
- A store that rejects after keeping part of a file leaves it. `listen-fire` removes the file; a Node host cannot, because a store that rejects answers no file value, so the kit has no name to give `remove`. Such a store removes what it started.

## When listen-fire cuts a read or an upload short

A read or an upload can be cut by a limit, by the store failing partway, or by the call's end.

The module's stream ends. What the call fails with depends on what the module then answers. A write method is one of `createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`, `ensureEventSubscription` and `removeEventSubscription`.

| The module answers | A write method | Any other method |
|---|---|---|
| Success | The call fails as `write_may_have_applied`, with the text below | The call fails as `adapter_error`, with the text below |
| A failure it typed `write_not_applied` | It stays `write_not_applied`, as the module gave it | The module's own failure, as it gave it |
| A failure it typed `write_may_have_applied` | It stays as the module gave it | The module's own failure, as it gave it |
| Any other failure | The call fails as `write_may_have_applied`, with the module's text first and the text below after it | The module's own failure, as it gave it |

The text is `the file "{name}" was cut short while "{module}" read it: {reason}`, or for an upload `the body of a request to {host} was cut short while "{module}" sent it: {reason}`.

- A request a module leaves running when its call returns is ended: the body stops and the connection is dropped, with `listen-fire refused this request: the call it was made for has ended`, or `listen-fire stopped this request: the call it was made for passed its deadline`. A request sent while the module loads, before any call, is refused: `a request to {host} was made by work that belongs to no call of "{module}"`.

## A module answers resolveFileRef with a stored copy

A module that owns a file answers `resolveFileRef` with `{ stored: <file value>, contentType? }` where it answered a URL. The module puts the bytes through its call's handle and answers the file value the handle returned.

- listen-fire accepts the answer only when the value, compared whole, is one the same call stored. Any other is refused: `"{module}" answered resolveFileRef with a file this call did not store`. A call made outside a run, and a module served as a process, can only answer a URL.
- The stored file's row records the module, the credential and the module's handle for it. Later in the same run, a need for the same file reads that copy and does not ask the module. Another run asks the module again.
- A store with no table of rows (a files module's own store) records nothing, so the module is asked each time.

## A module answers resolveFileRef with a link

A module that owns a file can answer `resolveFileRef` with `{ url }` instead. listen-fire fetches the link with a GET, and the bytes come to the program or to a `fire` from there.

- The fetch is held to the file limit and to the call time limit. A declared length over the file limit is refused before the body is read.
- listen-fire holds the file in memory while it stores it, up to the limit for one file. A module that stores the file itself, through its call's handle, is stored as the bytes arrive. When the store is the host's own folder, the host learns the copy's length from the folder and reads no body. When a files module is the store, the host asks the module for the whole file to learn its length and keeps none of it past that; what the host keeps of a file from a module is at most 16 MiB.
- The fetch is sent again after a 429, a 5xx other than 501, a connection that could not be made, and a connection that ended before the whole body arrived. It is four tries in all. The wait before the second try is up to half a second, and each next wait doubles it, to at most 8 seconds, chosen at random. A `Retry-After` of 1 to 120 seconds is waited as the vendor asks (a date is not read). At most 20 seconds are spent waiting. A wait that would pass the call time limit ends the tries, and the last answer is the result. The bytes of a try that failed are dropped.
- A 4xx other than 429, a 501, a link that is not HTTP, a body over the file limit and a call that ran out of time are not sent again.
- A read of a file whose link still fails fails the step and names the file. From 0.18.0 the program is no longer given an empty file. The text is one of `the vendor answered {status} for the file "{name}"`, `the vendor closed the connection before the whole file "{name}" arrived ({arrived} of {declared} bytes)` (or `... arrived ({arrived} bytes)` when the vendor declared no size), `the vendor could not be reached for the file "{name}": {reason}` or `the vendor's answer with the file "{name}" was not HTTP`. The text never holds the link, because a link can carry the vendor's signed token.
- A read of any file that a module owns, whose bytes cannot be had, fails the step the same way. From 0.18.0 the program is no longer given null. The text is `the file "{name}" could not be read: {why}`, and `{why}` is the module's own failure when its `resolveFileRef` fails, the store's text when the store refuses the copy (a file over the limit, a body that ends before its declared size, a tenant over its total), and `no one instance of '{module}' in this segment owns the file {handle}` when the module is not connected there or is connected more than once. A file with no owner, and a file in the project's own store that the store no longer holds, still read as unreadable: `bytes_unavailable` in the answer to the host, null to the program, and a warning in the trace. A program that wants to go on past a file it cannot read reads it inside `map`, `filter` or `all` with `onError: "warn"` (or `"ignore"`), which leaves out the member whose read fails; the run's own limits, a module call ceiling among them, are never forgiven.
- The host reads as many bytes as the answer declares and stops there. A vendor that sends more than it declared reads as a file of the declared length.
- A `fire` fetches the files of its arguments one after another inside its segment. A fire whose files are slow to fetch can use up the segment limit before the last one arrives. The segment then ends with `MOVENG_LIMIT_WALL_CLOCK: this segment took longer than {n} seconds`, and the `fire` that was waiting for its files starts no run.

## The files slot

A files module (`files=@builtin/local` or an installed module) keeps the bytes. [files-slot.md](files-slot.md) lists its methods. A file through one is at most 16 MiB and rides the envelope as base64. A files module without `files.delete` has no file deleted from it, and no row for a file it holds. `@lf/s3-files` lists no `files.delete` today.

## Cleaning up

A stored file nothing uses is deleted by a collection: `listen-fire files collect`, with `--dry-run` to list what it would do and write nothing. A dry run takes no lock and asks a files module nothing. The command ends non zero when a file could not be deleted.

A delete never follows a link. If a folder between the store's root and the file is a link, or the file is, nothing is deleted, the row is kept, and the collection reports the row as failed, naming what it found where.

A mention is the file's id, or a part of it, appearing in any column. For an id a files module chose, the scan looks for the id as written, as the host writes it in JSON, and its longest run of letters, digits, `-`, `_` and `.` when that run is at least 16 characters long. An id with no such run is never deleted.

A segment is the part of a run between two waits. It lasts at most the segment limit (900 seconds unless `MOVEMENT_MAX_SEGMENT_SECONDS` sets another; see [run limits](run-limits.md)). It writes what it holds to the database when it parks or ends. Until then a file value it holds is in memory only. A segment can run past its limit. Reads and model calls still in flight get five seconds, then are dropped. The fetches a write makes of vendor files before its call are reads, and are dropped with them: the write is then not sent. The run fails with the segment limit's failure (`MOVENG_LIMIT_WALL_CLOCK`), so no program sees the write as not applied. A write's own call to an external system, once started, is waited for, for as long as the call time limit allows. A `fire` that finds its segment stopped fetches, stores and fires nothing more, and the fetches it had in flight are dropped unread. So a stopped segment lasts at most the five seconds plus the call time limit past its limit.

A file is kept when any of these is true:

- **It is younger than 24 hours.**
- **Anything in the database mentions it.** The scan reads every table and materialized view in the database, in every column. One it cannot read in full stops the collection (below).
  - In SQLite that is every table but the store's own table of stored files and the tables that begin `sqlite_`.
  - In Postgres that is every table and every materialized view of every schema but the catalogs and `lf.stored_file`. A partition is read through the table it belongs to. A table made with table inheritance is read twice, once through its parent and once on its own, which changes nothing. A plain view is not read. A view over a foreign table, a function or a constant can show an id that no scanned table holds: that is not a mention. The scan needs Postgres 14 or newer.
  - A file the host stored is searched for by its uuid.
  - A Postgres column of type bytea, or a domain over it, is read as bytes.
  - Any other column is read as the text Postgres writes for it: text, json, jsonb, numbers, uuid, dates, enums, and arrays and composites of those.
- **The run that stored it is not over.** A run that is running or parked keeps its files. A run whose status or id listen-fire cannot read keeps them. A file stored with no run, and one whose run record is gone, are judged by their mentions.
- **A file stored while a program reads what it would act on** (a read walk) carries a run id of `read:` and a uuid. No record of such a read is kept, so such a file is deleted once it is 24 hours old and nothing mentions it.

A mention the scan cannot read does not keep a file. These are the cases:

- The file's id written in another spelling inside text or JSON, such as base64 or hex.
- A Postgres large object.
- A row in a Postgres foreign table, and anything held outside the database.

A collection stops and changes nothing when the scan cannot read the database in full. It says why, naming the table or column, and no collection deletes anything on that database until it is changed. It fails the same way every time until then. These stop it:

- A Postgres table or column that the role the host connects as cannot read: no `select` on the table or on one of its columns, or no `usage` on its schema.
- A Postgres table whose row level security would hide rows from that role. The scan turns `row_security` off for its own transaction, so Postgres refuses the read instead of returning fewer rows. The role reads past such a policy when it owns the table and the table does not force row level security, when it is a superuser, or when it has `bypassrls`.
- A Postgres column whose type holds bytea inside an array, a composite or a range (an array of bytea, a composite with a bytea field, a range of bytea, and these nested).
- A Postgres materialized view that was never populated, which Postgres refuses to read.
- A Postgres older than 14.

A collection marks a file it would delete and deletes it on a later collection once the wait has passed, if the file is still unused then. A mark is cleared when the file is mentioned or its run is open again. A collection that fails partway sets and clears no mark and deletes nothing. A mark set in the future does not delete a file.

The wait is the larger of one hour and twice the segment limit plus the call time limit (`callTimeout` in lf.yaml, 600 seconds unless set). With the defaults that is one hour. The database does not record when a segment began, so each process works the wait out from its own settings. Every process on one database must run with the same `MOVEMENT_MAX_SEGMENT_SECONDS` and the same `callTimeout`.

- A copy made for a vendor to fetch by URL lives 24 hours, whatever mentions it, and is deleted from `exposed/` in the host's own folder even when a files module is connected.
- A row a `put` left pending is deleted with its row after 24 hours.
- A half written file in the store's `.writing` folder is removed when it is older than 24 hours.
- A collection never touches a file with no row, a file of another tenant, or anything outside the store's own folders. A row that names a place the store never writes deletes nothing.
- A collection of a project whose run store is a module is refused: `the store module "{name}" keeps no table of stored files`.

`listen-fire serve` and a worker's `drain` start a collection beside their sweep, after each pass, once an hour: the database records the last start, so of any number of processes on one database one collects. A one shot `run` or `resume`, and `drain` with `--until-idle` or `--max-seconds`, start none. A failure or a panic of that collection is said once on standard error and ends only its thread. Only one collector runs at a time on a database, by a lock; a process that finds the lock held does nothing and leaves the database's record of the last start as it was, so another process may start a collection at once. That process asks again an hour later. A process that finds the lock held three times in a row says so once on standard error.

Three things to know:

- **A reference written out as text into another system is only text there.** A file's handle copied into a Slack message or another vendor's record does not keep the file.
- **The store grows as the database does,** until run records are deleted. A file whose run is over is kept for as long as anything in the database mentions it, for instance a run's saved input, which stays until the run record is deleted.
- **The limits above are what bounds it.** A tenant's stored files are at most 10 GiB.

One risk remains. A segment holds a file value only in memory until it parks or ends. If nothing in the database names that file at the second of two collections, the file can be deleted while the segment still needs it. Only a segment that began after the first collection can be caught this way, since the wait is at least twice the segment limit plus the call time limit. A run keeps the files it stored itself for as long as it is open. A file it only read, stored by another run, is not kept by it.

A program that meets this sees its read fail naming the file: `no stored document {handle} in {folder}`, or in a module `the file store failed: no stored document {handle}`.

## `fire` and files

A `fire` that passes a file stores its bytes before the fired run can start, in the firing run's name. The program is written as it is without files:

```
function pass_it_on(f: <file>) {
  write far-[:Notes]-> { Text: "ping:${File.read(f)}" }
}

function fire_a_file(run: <manual-[:Invocations]->>) {
  fire pass_it_on(File.from("hello", "text"))
}
```

(From `apps/cli/src/__test__/files_keeper_module/kit-writes/fire_a_file.mvt`, which `listen-fire modules test` runs.)

- A file the host already holds passes as it is. A file a vendor holds is fetched through its module when the `fire` runs, not when the fired run reads it, so the later run reads it even when the vendor no longer serves it.
- The same file named twice in the arguments is stored once. A `fire` whose run already exists stores nothing.
- A `fire` stores at most 200 files and 1,073,741,824 bytes of files; files that come from the same source count once, whatever they are named. The fetch does not count against the run's limit of module calls.
- A file that cannot be stored fails the firing run and starts no run. The text begins `fire cannot pass the file "{name}": ` and goes on with one of: `its module "{adapter}" is not connected here`, `more than one connection of its module "{adapter}" is connected here, so none owns it`, `it has no owner to fetch it from`, the module's or vendor's own failure, `it could not be stored ({reason})`, `a fire passes at most 200 files that are stored for it`, `a fire passes at most 1073741824 bytes of files that are stored for it, and with this one it would pass {n}`.
- Files stored before a failure are left to the collection.
- A dry run traces a `fire` and sends nothing, so nothing is fetched or stored.

## A write and files

A program takes a file that lives at one vendor and gives it to a write of another module. What the write's module receives depends on how it is served.

- **A component that declares `files`, called inside a run, receives every file of the write that has an owner as a stored file, with or without a link.** It reads it with `ctx.files.read`. It gets no link and does no GET. A file made from a web address, which has no owner, arrives as that address.
- **A file that lives at a vendor is stored first.** The host fetches it through the vendor's module and stores it in the run before the write is sent, the way a `fire` stores its files. The same vendor file in the same run is stored once, so a retry or a second write finds the copy. A file the host held already goes as it is.
- **A file with a `url` and no owner goes with its `url`.** Nothing is fetched or stored for it.
- **A module served by Node receives a link on the host's own address**, as before. The host reads the whole file into memory and copies it into its `exposed` folder, and the link lives 24 hours.
- **A call that is not made inside a run** (a command, an arrival) is lent no files, so a component called there still receives the link.
- **The limits of a `fire` apply to one write:** 200 stored files, 1,073,741,824 bytes of them, and 104,857,600 bytes for one. A write over a limit is not sent. Each refusal begins `this write cannot send the file "{name}": ` and goes on with the module's or vendor's own failure, `it could not be stored ({reason})`, `a write sends at most 200 files that are stored for it` or `a write sends at most 1073741824 bytes of files that are stored for it, and with this one it would send {n}`. The text holds no host path and no link.
- **A write whose file cannot be fetched or stored is not sent.** It fails as a refused write that was not applied.
- **The fetch is a read.** It ends with the segment's reads (see the segment limit above). The write is then not sent.
- **The fetch counts against the run's limit of module calls**, as the fetch of a write's file always did. A `fire`'s fetch does not.
- **No check of the segment's lease is made before each file.** The write itself is sent with no check, and the fenced write of the segment's end finds a lost lease. A `fire` checks, because it starts a run.
- **The host holds each file whole in memory while it stores it**, up to 104,857,600 bytes. A `fire` does the same.
- A stored file made this way belongs to the run like a `fire`'s copy, and the collection treats it the same. A call of another tenant cannot read it.

[host-families.md](host-families.md) has `runs.fire`.
