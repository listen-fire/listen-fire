# Module files

A program takes a PDF that arrived on WhatsApp and attaches it to a record in Attio. The module for Attio reads the PDF and uploads it in chunks, and the module for WhatsApp is asked for the bytes once. This page says which calls a module may move files in, which files a call may read, what the limits are, what a module sees when one is met, and how listen-fire deletes the files it stored when nothing uses them any more.

This page carries no version number of its own. It describes `listen-fire` from the release that ships it, for a module built with a module kit from the same release. [Writing a module](../writing-a-module.md#move-files) is the author's side. The adapter protocol describes [`resolveFileRef`](adapter-protocol.md#files) and the files slot is in [files-slot.md](files-slot.md).

- **Who reads this:** an operator running `listen-fire`, and anyone building another host for components.
- **Only a module built as a WebAssembly component moves files.** It declares `"files"` in `lf.capabilities`. A module served as a Node process is lent none in this release.
- **A module is never told a host path or a database address.** A failure of the file store reaches the module as its kind (`the file store failed while storing a file`, `while opening a file`, `while taking back a file`) or as the missing file's own handle. The full text goes to the operator's standard error.

## Which calls are lent files

A call is lent files when it is made inside a run, to a module that declares `files`, with one of these methods: `resolveEntity`, `getFieldValue`, `getRelated`, `iterateRelated`, `iterateRelatedPage`, `readRecord`, `createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`, `invokeFieldFunction`, `invokePlugin`, `resolveFileRef`.

- A call made while an arrival is judged is refused: `files are not lent while an arrival is judged`.
- A call made by a command, and a call of any other method (`describe`, `listEntryPoints`, `poll` and the rest), is lent none: `files are not lent to a "{method}" call`.
- A module that fills a role is lent none. A role module that declares `files` is refused when it is installed, published or loaded.
- `listen-fire modules test` runs its programs through a real `listen-fire run`, so its calls are lent files like any run's.

## Which files a call may read

Today, a call may read a file value that is in its own arguments or that it stored itself. listen-fire checks that the file belongs to the call's tenant. It does not check which run stored it.

- Passing a file value to a module gives that module the file.
- A file value of the same tenant that reaches a call by any road is readable: a file stored by another run, and a file shaped value a program wrote into a plain field.
- A value that names another tenant's file, a path outside the store, or a file an adapter holds is refused by the store's own text, for example `the file lf-files:movement-files/other/ab/x.pdf is not a stored document of this project`. A file that does not exist reads `the file store failed: no stored document {handle}`.
- A value that is not in the call's arguments and was not stored by the call is refused: `the file {file} is not in this call's arguments and was not stored by this call`.
- The owner intends to narrow this, so that runs that are not connected cannot share files unless a program writes the file somewhere both read. Until then, write a program as if any file of its tenant were readable by any module it hands a file to.

## One copy of a module serves every tenant that connects it

A module is loaded once and kept. Every tenant that connects it is served by that one copy, so a module is trusted with the files and requests of every tenant it serves. Calls on one copy may run at once.

- A call's requests are counted against that call's limits. The host gives each call an id, and the module's `fetch` names the call a request belongs to. listen-fire takes that name off the request before it leaves.
- A module chooses which of its own running calls a request is charged to. A module that names the wrong call makes that call fail with `this call moved 1073741824 bytes of files, the most one call may`. A module that misbehaves this way could already fail every call it serves.
- A request that names no call, or a call that is not running, is charged to every call that is running on that copy. Calls to a role module are not told apart today, so several at once share the charge.

## The limits

Every limit is a constant of `listen-fire`; no setting changes one. A limit that is met refuses the file or the call, and the module sees the text in the last column.

| What is counted | Limit | What the module sees |
|---|---|---|
| One file | 104,857,600 bytes (100 MB) | `the file "{name}" is over the limit of 104857600 bytes` |
| Files one call stores and reads | 200 | `this call stored 200 files, the most one call may` |
| Bytes one call stores, reads and sends | 1,073,741,824 (1 GiB) | `this call moved 1073741824 bytes of files, the most one call may` |
| Files one call holds open at once | 8 | `this call has 8 files open at once, the most one call may` |
| Bytes in flight, all calls of the host | 268,435,456 (256 MiB) | none: a stream that would pass it waits for another to end, until its call's time limit |
| Bytes in flight, one tenant | 134,217,728 (half of the host's) | none: its streams wait for its own to end |
| A tenant's stored files | 10 GiB, counted from the table of stored files | `this tenant's stored files would hold {bytes} bytes; it may hold {limit}` |
| A file through a files module | 16,777,216 bytes (16 MiB) | `the files module "{name}" takes a file of at most 16777216 bytes; this one is {n}` |
| A chunk | 65,536 bytes | none: a body is passed on in chunks of at most this size |
| A file's name, and its content type | 1,024 bytes and 255 bytes, no control character | `a file's name is at most 1024 bytes; this one is {n}` |
| A call's time | the project's `callTimeout`, 600 seconds unless `lf.yaml` sets another | `the file "{name}" was still being stored when this call's time limit of {s}s passed` |

- A stream reserves 131,072 bytes of the bytes in flight for as long as it is open, whether or not it moves.
- A file is declared to be `{declared}` bytes and the bytes that arrive are counted: `the file "{name}" was declared to be {declared} bytes, but {arrived} arrived`.

## When listen-fire cuts a read or an upload short

A read or an upload can be cut by a limit, by the store failing partway, or by the call's end.

- The module's stream ends. The call then fails whatever the module answers: `the file "{name}" was cut short while "{module}" read it: {reason}`, or for an upload `the body of a request to {host} was cut short while "{module}" sent it: {reason}`.
- A write method fails as `write_may_have_applied`. Any other method fails as `adapter_error`.
- When a module's own failure follows a cut, a write still fails as `write_may_have_applied`, with the module's text first and the cut after.
- A request a module leaves running when its call returns is ended: the body stops and the connection is dropped, with `listen-fire refused this request: the call it was made for has ended`, or `listen-fire stopped this request: the call it was made for passed its deadline`. A request sent while the module loads, before any call, is refused: `a request to {host} was made by work that belongs to no call of "{module}"`.

## A module answers resolveFileRef with a stored copy

A module that owns a file answers `resolveFileRef` with `{ stored: <file value>, contentType? }` where it answered a URL. The module puts the bytes through its call's handle and answers the file value the handle returned.

- listen-fire accepts the answer only when the value, compared whole, is one the same call stored. Any other is refused: `"{module}" answered resolveFileRef with a file this call did not store`. A call made outside a run, and a module served as a process, can only answer a URL.
- The stored file's row records the module, the credential and the module's handle for it. Later in the same run, a need for the same file reads that copy and does not ask the module. Another run asks the module again.
- A store with no table of rows (a files module's own store) records nothing, so the module is asked each time.

## The files slot

A files module (`files=@builtin/local` or an installed module) keeps the bytes. [files-slot.md](files-slot.md) lists its methods. A file through one is at most 16 MiB and rides the envelope as base64. A files module without `files.delete` has no file deleted from it, and no row for a file it holds. `@lf/s3-files` lists no `files.delete` today.

## Cleaning up

A stored file nothing uses is deleted by a collection: `listen-fire files collect`, with `--dry-run` to list what it would do and write nothing. A dry run takes no lock and asks a files module nothing. The command ends non zero when a file could not be deleted.

A file is kept when any of these is true:

- **It is younger than 24 hours.**
- **Anything in the database mentions it.** Every table of the project's database is searched, in every column: text, JSON and binary. In SQLite that is every table but the store's own table of stored files and the tables that begin `sqlite_`. In Postgres it is every table of every schema but the catalogs and `lf.stored_file`. A file the host stored is searched for by its uuid. A file in a files module is searched for by the id the module chose, as written and as `listen-fire` writes JSON, and by the longest run of letters, digits, `-`, `_` and `.` in it, when that run is 16 characters or longer. An id with no such run is never deleted. A Postgres column whose type is bytea inside an array, or an array of bytea, stops the collection by naming the column, and nothing is deleted; a domain over bytea is read as bytes.
- **The run that stored it is not over.** A run that is running or parked keeps its files. A run whose status or id listen-fire cannot read keeps them. A file stored with no run, and one whose run record is gone, are judged by their mentions.
- **A file stored while a read walk ran** (`read:` and a uuid in the row's run) is judged as one whose run record is gone: no table records a read walk in flight, so what protects its file is the 24 hours and the mentions.

A collection marks a file it would delete and deletes it on a later collection at least an hour after, if the file is still unused then. A mark is cleared when the file is mentioned or its run is open again. A collection that fails partway sets and clears no mark and deletes nothing. A mark set in the future does not delete a file.

- A copy made for a vendor to fetch by URL lives 24 hours, whatever mentions it, and is deleted from `exposed/` in the host's own folder even when a files module is connected.
- A row a `put` left pending is deleted with its row after 24 hours.
- A half written file in the store's `.writing` folder is removed when it is older than 24 hours.
- A collection never touches a file with no row, a file of another tenant, or anything outside the store's own folders. A row that names a place the store never writes deletes nothing.
- A collection of a project whose run store is a module is refused: `the store module "{name}" keeps no table of stored files`.

`listen-fire serve` and a worker's `drain` start a collection beside their sweep, after each pass, once an hour: the database records the last start, so of any number of processes on one database one collects. A one shot `run` or `resume`, and `drain` with `--until-idle` or `--max-seconds`, start none. A failure or a panic of that collection is said once on standard error and ends only its thread. Only one collector runs at a time on a database, by a lock; a process that finds the lock held does nothing, and its hour is not used up.

Three things to know:

- **A reference written out as text into another system is only text there.** A file's handle copied into a Slack message or another vendor's record does not keep the file.
- **The store grows as the database does,** until run records are deleted. A file whose run is over is kept for as long as anything in the database mentions it, for instance a run's saved input, which stays until the run record is deleted.
- **The limits above are what bounds it.** A tenant's stored files are at most 10 GiB.

The gap that remains: a value held only in a running call's memory, whose last mention in the database was removed between the two scans, can lose its file. It is possible from the second scan until the file's row is deleted.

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
- A `fire` stores at most 200 files and 1,073,741,824 bytes of files. The fetch does not count against the run's limit of module calls.
- A file that cannot be stored fails the firing run and starts no run. The text begins `fire cannot pass the file "{name}": ` and goes on with one of: `its module "{adapter}" is not connected here`, `more than one connection of its module "{adapter}" is connected here, so none owns it`, `it has no owner to fetch it from`, the module's or vendor's own failure, `it could not be stored ({reason})`, `a fire passes at most 200 files that are stored for it`, `a fire passes at most 1073741824 bytes of files that are stored for it, and with this one it would pass {n}`.
- Files stored before a failure are left to the collection.
- A dry run traces a `fire` and sends nothing, so nothing is fetched or stored.

[host-families.md](host-families.md) has `runs.fire`.
