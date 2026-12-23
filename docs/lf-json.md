# `listen-fire --json`

When an agent drives `listen-fire`, it adds `--json` to a command and reads one JSON document from stdout, on one line. Without the flag, the command prints text for a person as usual. Exit codes are the same either way: `check` exits 1 on any error, and a command that runs things exits 1 when any run failed.

- When the command itself fails, stdout is `{"error": "<message>"}` and it exits 1.
- A usage mistake, such as a missing argument, still prints to stderr and exits 2.
- Keys are camelCase. A value that does not apply is `null`, never left out.

## `listen-fire check --json`

```json
{ "ok": true, "files": 1, "errors": 0,
  "diagnostics": [{ "code": "MOV_PARSE", "severity": "error", "file": "/abs/movements/a.mvt",
    "span": { "line": 1, "column": 1, "endLine": 1, "endColumn": 9 },
    "message": "…", "fixes": [] }] }
```

- `severity` is `error`, `warning` or `info`. `ok` is true when no diagnostic is an error.
- `fixes` holds the checker's exact rewrite, as `listen-fire upgrade` applies it. There is at most one, and the list is empty when the checker offers none.
- A diagnostic may carry `hint`, a sentence to try. When a program names an adapter that nothing supplies and the name could be a registry module, `MOV_IMPORT_UNKNOWN` carries `If <name> is a module from the registry, run listen-fire add <module name>.` The hint is not an error and changes no count.
- A credential a program uses that is not in your secrets is a diagnostic with code `MISSING_CREDENTIAL`.
- A problem with the installed modules is a diagnostic whose `file` is the project's `lf.lock` and whose span is `1:1`. Its code is `LOCK_FORMAT_UNKNOWN`, `LOCK_FIELD_UNKNOWN`, `LOCK_UNREADABLE`, `MODULE_NOT_INSTALLED`, `MODULE_MANIFEST_MISMATCH`, `MODULE_CHECKSUM_MISMATCH`, `MODULE_NOT_READABLE`, `MODULE_FOLDER_LINKED`, `MODULE_KIND_NOT_INSTALLABLE`, `MODULE_PROTOCOL_UNSPOKEN` or `MODULE_NAME_TAKEN` (an error), or `MODULE_NOT_LOCKED` (a warning). `check` reads these first, with no network, and stops after them when any is an error.

`listen-fire check --functions` adds, after each file's diagnostics, one line per function of the file, and `listen-fire check --functions --json` adds a top level `functions` array, in file order then source order. Without `--functions`, neither is printed, and the diagnostics and the exit code are the same. Each line reads:

```
/abs/movements/a.mvt: check() -> boolean  exported  suspends: no  writes: -  links: -  reads: -  ai: no  now: yes  fires: -  complete: yes
```

- The lines are for a person to read; a program reads `--json`. A type or a name can hold a comma or a space, so a line does not split back into its parts.
- A parameter is `name: type`, and one a caller may leave out is `name?: type`, as a plugin's signature prints it. A list is joined with `, `, and an empty list is `-`. A function with no return type leaves out ` -> …`, and one that is not exported leaves out `exported`.
- Each `functions` entry is `{ "file", "name", "parameters", "returns"?, "exported", "effects" }`. Each parameter is `{ "name", "type"?, "optional"? }`; `optional` is `true` only on a last parameter a caller may leave out. `effects` is `{ "suspends", "writes", "links", "reads", "ai", "now", "fires", "complete" }`. `complete: no` means the check could not follow every call, so the function may do more than the line says. A call into an imported function is followed into its file; a connection or a function that file declares is listed as `path:name` (`lib/a:crm`). The prefix is the library's key as the import writes it, the same key `runs.fire` takes; it is not a path on the machine and is not relative to the importing file. What each member means is in [embedding](embedding.md#what-a-function-may-do).
- `file` is written as a diagnostic's `file` is: the file's absolute path on the machine that ran the check. Key a function on its `name` and your own name for the file.

A file with an error, a parse error included, has no list. Its functions are not listed, which is not the same as a file with no function:

- The lines give one line for that file in place of its functions: `/abs/movements/a.mvt: functions not listed: the file has errors`.
- `--json` names it in `unlistedFiles`, an array of paths written as `file` is, beside `functions`. `functions` holds only the files that were listed. `unlistedFiles` is empty when every file was listed, and absent when `--functions` was not asked.
- In a project of two files, one with an error, the other's functions are listed and the one with the error is in `unlistedFiles`.
- When the check stops before it reads the files (an installed module or a credential is refused, above), neither `functions` nor `unlistedFiles` is written.
- An `engine:` pin in `lf.yaml` this release does not read fails the command before any file is checked, and exits non-zero. The lines print only the refusal, on standard error (`lf.yaml pins engine 99.0.0, newer than this listen-fire (…); upgrade listen-fire`). `--json` prints `{ "error": "lf.yaml pins engine …" }`, with neither `functions` nor `unlistedFiles`.

## `listen-fire catalog --json`

This prints the catalog snapshot (`{ "contractVersion", "adapters", … }`) that your files are checked against. It has a schema for every connection the project holds, meaning each installed module and each credential for it, whether a program connects it or not. Without `--json`, `listen-fire catalog` prints each of those connections as text, in the notation of `listen-fire modules show`.

- `listen-fire catalog <address>` has no JSON form yet, so `--json` with an address prints `{ "error" }`.
- When credentials are missing, it prints `{ "error", "missingCredentials": [diagnostic…] }` and exits 1.
- When a connection can't be described, because its server is down or its credential was refused, stdout has the snapshot of every other connection. Stderr has one line `connection <name>: could not be described: <why>` for each such connection, and it exits 1.

## `listen-fire run <movement>`, `run --event`, `run --poll`, `run --webhook`, `resume [<run-id>]`

```json
{ "ok": true,
  "runs": [{ "runId": "…", "file": "hello", "movement": "hello", "entry": "fired",
    "status": "completed", "writes": 0, "writeRecords": [], "dryRunWrites": null, "traceEntries": 0, "error": null,
    "writeFailed": null, "returned": { "value": "Hello, Ada!" } }],
  "redelivered": ["…"] }
```

- `entry` is `fired`, `resumed` or `rerun`. `status` is `completed`, `parked`, `failed` or `leaseLost`.
- A delivery `run --webhook` did not take prints `{ "error": "…", "status": 406 }`, where `status` is what the module's door answered. A delivery no door answered (the connection takes no webhooks, the body file cannot be read) has no `status`.
- `ok` is false when any run failed. `dryRunWrites` is an array only under `--dry-run`.
- When a run fails and its files name an adapter that nothing supplies, and the name could be a registry module, the run's `error` text ends with the same hint `check` gives (`If <name> is a module from the registry, run listen-fire add <module name>.`), one line for each such adapter. This holds for `run`, `resume` and `rerun`. The hint is not stored with the run, so `runs show` does not print it.
- `writeFailed` says whether the write the run failed on was applied:
  - `notApplied`: running again cannot apply it twice. The vendor answered "slow down" until the retries were spent, the connection was never made, the vendor refused the write as wrong and the module says so, or the vendor refused the credential on a write. A refused credential gives it only when no earlier request of the same call was applied. Saying so is the module's duty ([Errors](contracts/adapter-protocol.md#errors)).
  - `mayHaveApplied`: the write may have been applied. Its answer was lost, the vendor answered with a server error, or the call made one request the vendor took before it failed.
  - `null`: the run failed elsewhere, or the module said neither. A write the vendor turned down as wrong (400, 409, 422) is `notApplied` when the module says so, as Airtable does, and `null` when the module throws its own error for it, as the other bundled modules do.
- `writeRefused` is present only when the run failed on a write its module refused with a kind: nothing in the program handled the refusal, or a handler is written and the record type does not declare the kind (`MOVENG_WRITE_REFUSAL_UNDECLARED`). A handled refusal of a declared kind does not fail the run and sets nothing. `{ "kind": "LegalHold", "recordType": "Case" }`. `kind` is the module's, `recordType` is the type that was written. Its `writeFailed` is `notApplied`. It is set only when the failed call created or updated a record. A run that failed any other way has no `writeRefused` member.
- `--record <none|places|values>` says what the run's trace records of each step ([run-trace.md](contracts/run-trace.md)). Without it nothing extra is recorded, and the stored trace is as before. The run keeps its level, so its resumes and reruns record the same. `runs show` prints a recorded step at its file and line.
- `writeRecords` lists each write this entry into the run made, in order, in the same form as `runs show` (below). A dry run's writes have `committed` false. Without `--json`, a line for each write follows the run's line.
- `redelivered` has a line for each listen that had already seen the event's idempotency key.
- `returned` is what the program returned, once the run has completed. It is `null` before then, or when the program returned nothing. It takes one of these forms:
  - `{ "value" }`;
  - `{ "json" }`, its JSON as a text, when it nests more than 64 levels deep;
  - `{ "truncated": true, "bytes", "preview" }` when its JSON is over 64 KiB, with `preview` the start of that JSON;
  - `{ "unwritable": "<why>" }` for a value with no plain form, such as a function.
- A file in the returned value appears as its reference (`__brand`, `name`, `contentType`, `size`, and `source`: its owner and handle), never its bytes.
- When `resume` finds nothing parked, or nothing due in what is parked, `runs` is empty.

## `listen-fire cancel <run-id> [--reason t] [--fired]`

It prints `{ "ok": true, "runId": "…", "result": "cancelled" }`. `result` is `cancelRequested` when another listen-fire process is stepping the run. Cancelling a run that is neither running nor parked prints an `{"error"}`.

With `--fired` it cancels the run and every open run it fired, and those runs fired in turn, and prints `{ "ok": true, "runId": "…", "fired": [{ "runId": "…", "result": "cancelled" }] }`. `fired` lists the run itself first, then the runs it fired, oldest first, breadth first. `result` is `cancelled` or `cancelRequested` as above, or the status of a run that had already ended, which is left as it was (the runs it fired are still visited). A run that settles while the walk is under way is reported with the status it settled in. A run that cannot be read or cancelled is an entry `{ "runId": "…", "result": "error", "error": "…" }` and the walk goes on past it. A run whose fired runs cannot be listed is one entry, with its own `result` and an `error` naming the listing failure (so `ok` is `false`); the walk cannot go on past it. When some runs were cancelled and some were not, the document has `"ok": false` and the exit status is 1. It prints an `{"error"}` when nothing in the tree is open, or when nothing in it could be cancelled and at least one run failed.

## `listen-fire runs --json`

`{ "runs": [{ "runId", "file", "movement", "status", "startedAt", "finishedAt", "attempt", "stranded" }] }`, the 50 most recent first.

- `finishedAt` is when the run completed or failed. It is `null` while the run is running or parked.
- `status`, `startedAt` and `finishedAt` are the latest attempt's. `attempt` is that attempt's number, 1 unless the run was rerun.
- `stranded` is true for a parked run waiting on a record that was deleted ([stranded waits](contracts/stranded-waits.md)). Without `--json`, its status reads `parked (stranded)`.

## `listen-fire runs show <run-id> --json`

```json
{ "run": { "runId", "file", "movement", "status", "startedAt", "finishedAt", "attempt", "deliveryId", "firedAt", "languageVersion",
  "event": {…}, "chain": [ "…" ], "firedBy": { "run": "…", "at": "s0" }, "fired": [{ "run": "…", "function": "Decide" }], "writes": 0, "writeRecords": [ … ], "error": null, "writeFailed": null, "returned": { "value": … }, "outcome": {…},
  "costMicrodollars": 0.0, "traceEntries": 0, "trace": [ … ],
  "parked": [{ "address": "…", "reason": "timer", "wakeAt": "…" }],
  "stranded": [{ "waitId": "…", "adapterType": "slack", "edge": "Interactions", "key": "C1:…", "at": "…", "says": "waiting on Interactions of slack C1:… — its record was deleted, so nothing will arrive; a race with a sleep is the way out" }],
  "attempts": [{ "attempt": 1, "status", "startedAt", "finishedAt", "writes", "writeRecords", "error", "writeFailed", "writeRefused" }],
  "cancelRequested": false, "cancelReason": null } }
```

- `deliveryId` is the delivery the run came from (see `listen-fire deliveries show`). It is `null` for a run started by `listen-fire run`, a cron tick or a poll.
- `languageVersion` is the version string the run is pinned to. A store from before pins were versions holds the integer 5, which is read as this release's version.
- `event` is the event that started the run. `outcome` is what the store recorded when the run last settled.
- `chain` lists the runs whose writes led to the run, oldest first: each run's write caused the next one's arrival. It is empty when no run's write caused this one. A chain longer than `loopDepth` in `lf.yaml` (default 10) pauses the listen that would continue it (`LISTEN_LOOP`, shown by `listen-fire listens`).
- `firedBy` is present only for a run that a `fire` statement started: `run` is the run that fired it and `at` the statement's address in that run. `fired` lists the runs this run fired, oldest first, each with the function it runs. It is empty when the run fired nothing. A fired run whose row cannot be read is listed with `"function": null`. When the list itself cannot be read, `fired` is empty and `firedError` carries the store's message; `firedError` is absent otherwise.
- `writes` counts the writes the run made over every entry into it, a resume's included.
- `writeRecords` lists each write, in order, as `{ "adapter", "recordType", "recordId", "action", "committed", "values" }`. A link also has `link`: `{ "edgeName", "toRecordType", "toExternalId" }`.
  - `action` is `create`, `update`, `attach` (an update that changed nothing), `noop`, `delete`, `link`, `unlink` or `match`.
  - `committed` is false for a rehearsed write.
  - `values` are the fields the write set, with a file as its reference. Over 2 KiB of JSON they become `{ "truncated": true, "bytes", "preview" }`, and nested more than 64 levels deep they become `{ "json" }`.
  - The first 100 writes are listed. It is `null` for a run that settled before listen-fire kept writes.
  - A failed run lists the writes it made before it failed, including the failing step's.
- `writeFailed` says whether the write the run failed on was applied:
  - `notApplied`: running again cannot apply it twice. The vendor answered "slow down" until the retries were spent, the connection was never made, the vendor refused the write as wrong and the module says so, or the vendor refused the credential on a write. A refused credential gives it only when no earlier request of the same call was applied. Saying so is the module's duty ([Errors](contracts/adapter-protocol.md#errors)).
  - `mayHaveApplied`: the write may have been applied. Its answer was lost, the vendor answered with a server error, or the call made one request the vendor took before it failed.
  - `null`: the run failed elsewhere, or the module said neither. A write the vendor turned down as wrong (400, 409, 422) is `notApplied` when the module says so, as Airtable does, and `null` when the module throws its own error for it, as the other bundled modules do.
- `writeRefused` is present only when the run failed on a write its module refused with a kind: nothing in the program handled the refusal, or a handler is written and the record type does not declare the kind (`MOVENG_WRITE_REFUSAL_UNDECLARED`). A handled refusal of a declared kind does not fail the run and sets nothing. `{ "kind": "LegalHold", "recordType": "Case" }`. `kind` is the module's, `recordType` is the type that was written. Its `writeFailed` is `notApplied`. It is set only when the failed call created or updated a record. A run that failed any other way has no `writeRefused` member.
- `returned` is what the program returned, in the forms listed under `listen-fire run` above. Every run records it, however it was started.
- `trace` is `null` when the run's store can't hand entries back, as with a store module over its wire. `traceEntries` is always the count.
- `parked` is what the run waits on now. It is empty unless `status` is `parked`.
- `stranded` lists each wait the run is parked on whose record was deleted, so nothing will arrive on it. It is empty unless `status` is `parked`. `key` is `null` for a record already gone when the wait opened. `at` is when the store found the wait parked on a deleted record ([stranded waits](contracts/stranded-waits.md)).
- `attempts` lists every attempt of the run, oldest first. The last is the latest, with the run's own `status`, `writes`, `error`, `writeFailed` and `writeRefused`. A run that was never rerun has one.
- Without `--json`, `listen-fire runs show <id>` prints text: the status and error, the run's cost (`cost: $0.0025`, the same total as `costMicrodollars` to four decimal places, a total too small for them to its first two digits that are not zero, `cost: $0.000049`; absent when the run spent nothing), `fired by run <id> at <address>` and a `fired run <id> (<function>)` line for each run it fired (`(unknown: its row could not be read)` for one whose row cannot be read, and `fired runs could not be listed: <message>` when the list cannot be read), the event once (each record that arrived, with the fields its record type declares), a line for each write and each trace entry, what the run is parked on, and its attempts when there were several.

## `listen-fire runs rerun <run-id> [--force] --json`

This runs a failed run again as its next attempt and prints `{ "ok", "runs": [<run>], "redelivered": [], "attempt": 2 }`. The run has the same form as under `listen-fire run`, with `entry` `rerun`. It exits 1 when the attempt failed.

A failed run that a `fire` started has no listen, so it is rerun from the top on its saved arguments, its `firedBy` and its chain, after its function is checked again against the file as the project holds it now. When that function is gone or no longer takes those arguments, the rerun fails with the reason as an `{"error"}`.

A run that fires runs `fire` again when it is rerun: each `fire` statement starts a new run, and the runs the earlier attempt fired stand as they are.

When the rerun is refused, it prints `{ "ok": false, "runId", "refused", "error", "status", "attempt", "committedWrites", "firedRuns" }` and exits 1. `refused` is one of:

- `notFailed`: the latest attempt did not fail. `status` says what it is, and `attempt` which attempt it is. For a completed run, `error` is `run <id> succeeded on attempt <n>; nothing to rerun`.
- `busy`: another listen-fire process holds the run. `status` and `attempt` are `null`.
- `committedWrites`: the failed attempt committed writes, or the run fired runs, before it failed. `committedWrites` lists the writes in the same form as `writeRecords`, and `firedRuns` the ids of the runs it fired (both `[]` when there are none, `null` for the other refusals). `--force` reruns it anyway, and fires again.
- `writeMayHaveApplied`: the failed attempt failed on a write that may have been applied (its `writeFailed` is `mayHaveApplied`). A rerun from the start may make that write again. `committedWrites` and `firedRuns` are `null`. `--force` reruns it anyway.

An unknown run prints an `{"error"}` and exits 1. So does a run whose program no listen fires now, or whose program does not check.

## `listen-fire deliveries --json`

`{ "deliveries": [{ "id", "subscriptionId", "externalId", "receivedAt", "source", "inline", "replayOf", "eventCount", "runs": [{ "id", "status" }] }] }`, the 50 most recent first.

- `--subscription <id>` keeps one subscription's deliveries.
- `--since` keeps those received at or after a time: an ISO instant, or `<n>h` or `<n>d` before now.
- `source` is `webhook`, `hook`, `emit` or `cli`.
- `externalId` is the provider's delivery id, or `null`.
- `inline` is true when the events ran inside the request.
- `replayOf` names the delivery that a `listens replay` repeats.

## `listen-fire deliveries show <id> --json`

`{ "delivery": { …the listing's fields, "events": [{ "external", "event" }], "requestKept" } }`

- `runs` is empty for a delivery that no listen took.
- `requestKept` says whether the request it was received as is kept. A replay keeps none, and past `deliveries.retainDays` the request is forgotten.
- With `--request`, the document also carries the request. It may hold personal data, and is never printed without the flag.
  - For a webhook: `"request": { "method", "path", "query", "headers", "body", "checkpoint"?, "arrivalIds" }`. `body` is base64. Only the headers its module says it reads are kept, never a signature. `body` and `query` are as received, except that the fields its module says may hold a credential are removed. `arrivalIds` are the arrivals it brought, which is everything a replay judges again.
  - For a poll's delivery, the page the poll read: `"request": { "adapter", "install"?, "credential"?, "arrivals" }`.
- Without `--json`, it prints the same document, indented.
- An unknown id prints `{"error": "no delivery <id>"}` and exits 1.

## `listen-fire modules --json` and `listen-fire connect --json`

`{ "modules": [{ "name", "kind", … }] }`. A bare `connect` prints the same document. It holds names only, never secrets.

- `kind` is `external`, with `state`, `how`, `installSetUp`, `install` and `credentials` (names).
- `kind` is `core`, with `slot`, `state`, `setUp` and `setupNote`.
- `kind` is `package`, with `state` (`not installed`) and `bundled`.
- A module that comes with the release also has `description`, the first sentence of its package's description.

## `listen-fire modules show <module or module folder> --json`

`{ "module", "kind", "description", "installedAs", "folder", "readOnly", "schema": { "source", "why"? }, "collections", "records", "writes", "listens", "credentials", "settings", "plugins", "connectNeeds", "protocolMinor" }`

- Give a module's name (`@lf/airtable`) inside a project. Give a module's folder as a path (`./weather`, `../weather`, `/work/weather`) anywhere: a path never looks for a project, and the module can have any name. A bare word such as `airtable` is the module of that name when the project here has one, and a folder of that name in the current folder when it does not.
- A module that runs from its source is started with Node on this machine, as `modules test` does. A built WebAssembly file is not started that way.
- `module` is the name. For a folder, it is `lf.name` from the folder's `package.json`.
- `installedAs` is what the project calls the module, or `null` when it is not installed here. It is always `null` for a folder.
- `folder` is the folder the module was read from, as a whole path, or `null` for a module given by name.
- It exits 0 when it read the module. It exits 1 and prints `{"error"}` when it could not, for example when the folder has no `package.json` or its module file is not built, when a name is given outside a project, or when a bare word is neither a module of the project nor a folder. A refused folder gets the same words `modules test` gives it, without the kit's prefix. It exits 2, with the usage on stderr and nothing on stdout, when it is given no module or more than one and the command runs in a project; outside a project it exits 1, for want of one.

- `kind` is `adapter`, `plugin` or `<slot> slot`.
- `schema.source` is one of:
  - `module`: read from the module, with no account needed;
  - `account`: the types come from the connected account, so `collections`, `records` and `writes` are empty;
  - `unread`, with `why`.
- `collections` are `{ name, target, readable, listenable, description? }`.
- `records` are `{ name, description, fields: [{ name, type }], pinned, edges: [{ name, target, readable, listenable }] }`. A `type` is written as a program writes it (`text[]`, `text | null`, `"open" | "paid"`). An edge you can only write along is left to `writes`.
- `writes` are `{ along, target, fields: [{ name, required }] }`.
- `listens` is `{ triggers, pollSeconds }`: the triggers the module supports, and its poll interval in seconds (`null` when it declares none).
- `connectNeeds` are the flags that `connect --yes` can't choose a default for.
- `protocolMinor` is the minor version of adapter protocol 2 that the module needs its host to speak. It is `null` for a slot module.

`listen-fire modules show <module> [--packages] --json` of a Node module, or of a name the project does not hold and the modules list does, prints another object. It holds `from` (`the modules list` before install, `lf.lock and the installed folder` after), `runs` (`node` or `component`), `installed`, `installedAs`, `package`, `start`, `integrity`, `engines`, `packages` (after install, the number npm placed), `pinnedPackages` (the shrinkwrap's count, `null` when no fact was read), `installedBytes`, `installScripts`, `source`, `revision`, `reaches`, `anyHost`, `reachesAnyHost`, `holdsKey`, `problem`, `doesNotLimit` (the lines that say what listen-fire does not limit) and, with `--packages`, `packageList`. After install `source` and `revision` are `null`, because `lf.lock` does not record them. `problem` says why a folder is not the one this machine installed (`NODE_MODULE_NOT_INSTALLED_HERE: <text>` when a start would refuse it), and no fact is read from that folder; the exit code is still 0. [What `modules show` prints](contracts/module-lock.md#what-modules-show-prints) has the text. In the role module's older object `runs` is `true` or `false`, whether this release runs the role.

## `listen-fire modules publish <module folder> --json`

```json
{ "module": "@lf/airtable", "version": "0.14.0", "address": "ghcr.io/listen-fire/modules/airtable",
  "checksum": "sha256:…", "digest": "sha256:…", "size": 1830512, "reaches": ["api.airtable.com"],
  "protocol": 2, "protocolMinor": 6, "published": true }
```

- `address` is where the module goes. `checksum` is the sha256 of the module file, and `size` is its length in bytes.
- `digest` is the checksum of the release: the sha256 of the registry entry, which covers the module file and its manifest. It is the value the modules list records for this version.
- `reaches` lists the hosts the module may send requests to.
- `reachesAnyHost` is the module's sentence of why it may send requests to any host, or `null` when it declares none. `listen-fire modules show --json` of a role module carries it too.
- `protocol` and `protocolMinor` are the adapter protocol the module states when it starts.
- `published` is `false` with `--dry-run`, which sends nothing.
- It exits 0 when it published the module, or found nothing to refuse with `--dry-run`.
- It exits 2, with the usage on stderr and nothing on stdout, when it is given no folder or more than one.
- It exits 1 when it refused the module or the registry refused it. It prints `{ "error", "code" }`: the message, and its code apart from it, such as `PUBLISH_VERSION_EXISTS` when the registry already has the version. Without `--json` the same message ends with the code in brackets.

## `listen-fire modules test <module folder> --json`

This runs the module test kit and prints its report, the same document it writes to `kit-report.json` in the module's folder. It exits with one of three codes:

- 0: the report has no failure.
- 1: the module, its fake or its facts failed. This is a report with a failure, or a stop before any report: the fake did not start, a write program does not check, `lf.kit` is not valid, `modules show` failed for the module, or the module could not sign in on its fake. It prints `{"error"}` for a stop.
- 2: the kit's own trouble, or a wrong use of it. Its proxy could not start, its temporary project could not be made, a flag was used wrongly (such as `--connect-with` without `--live`), the folder was refused (for example, it has no `package.json`, or its module file is not built), it could not start its own `listen-fire`, or it was interrupted. It prints `{"error"}`, and the error starts `the kit's own error, not a verdict on the module`.

```json
{ "module": "@lf/kit-fixture", "listenFire": "…", "ok": true, "failureCount": 0,
  "restsOn": { "source": "description", "url": "https://kit-fixture.invalid/openapi.yaml", "sha256": "…", "shapes": null },
  "coverage": { "collections": { "done": 2, "of": 2 }, "links": { "done": 1, "of": 1 }, "writes": { "done": 1, "of": 1 },
    "secondPage": true, "failures": [] },
  "messages": { "checked": 18, "failures": [], "couldNotCheck": [], "error": null },
  "passes": [{ "pass": "clean", "programs": [{ "program": "kit_reads", "runId": "…", "ok": true, "failures": [], "note": null }], "failures": [] }] }
```

- `listenFire` is the version of the `listen-fire` that ran the kit.
- `ok` is true when `failureCount` is 0. `failureCount` counts every failure in `coverage`, `messages` and `passes`, and one for each pass in which no program ran.
- `restsOn` says what the fake was checked against: `{ "source": "description", "url", "sha256", "shapes" }` for the vendor's description, `{ "source": "shapes", "file", "recordedAt" }` for recorded shapes alone, or `{ "source": "documentation" }`. With a description, `shapes` is `{ "file", "recordedAt" }` when shapes recorded from the real system were checked too, and `null` otherwise.
- `coverage` is what the clean run reached:
  - `collections` counts the collections a program can read, and how many returned at least one record.
  - `links` counts the links of every record type, and how many landed on at least one record. The kit follows each link where its record type is first reached from a collection, up to three links away, from the first three records of each list; a link none of them carries is read once more on the records one level down. A record type that only a listen reaches is left out.
  - `writes` counts the record types a program can create, and how many a write program created.
  - `secondPage` is true when one run asked for the same list twice with different queries, or with different bodies for a request an `onlyReads` pattern matches or a `kindByBody` entry tells is a read (with `kindByBody` declared, two bodies that differ only in their top level `id` are the same request). It is `null` when no second page was judged: `secondPageNotApplicable` then says the module has no collection a program can read, or `secondPageNotJudged` says every list the kit reads is of a type `neverPages` declares.
  - `failures` names each one missed, with what to do about it.
- `messages` counts the requests and answers checked against the vendor's description and any recorded shapes: `{ "checked", "failures": [{ "message", "says" }], "couldNotCheck": [{ "what", "where" }], "error" }`. `checked` counts a request only when it matched an operation the description lists, and an answer only when it was examined. It is `null` when there was nothing to check them against.
  - `message` names one message, such as `GET /things answer`, and `says` what in it the description does not allow.
  - `couldNotCheck` lists what the kit cannot check, and where: a schema keyword it does not handle, a body that is not JSON, a parameter style it does not decode (such as a `deepObject` query parameter), a parameter or body with no schema, a reference it cannot follow, or a refusal's body the description declares no content for. These are never failures.
  - `error` says why the vendor's description could not be loaded: it could not be fetched, or its checksum is not the one the module declares. The messages then went unchecked, and that counts as one failure. It is `null` otherwise.
- `passes` lists the runs: the clean run (`clean`) first, then one pass for each kind of trouble the kit causes, in this order: `slowDown`, `serverErrorReads`, `serverErrorWrites`, `lostAnswerReads`, `lostAnswerWrites`, `failsEveryTimeReads`, `failsEveryTimeWrites`, `notSignedIn`. Each trouble pass runs every program except `kit_reads_nested` on a freshly started fake. The three writes passes leave out `kit_reads`, which writes nothing. Each pass also has `failures`: empty, or one text when none of its programs ran, which counts as one failure. Each program is one run:
  - `program` is its function: `kit_reads` is the program the kit writes to read every collection, `kit_reads_nested` is the second small read the kit writes only when a link landed nothing in the first (it runs once, in the clean run), and the others are the module's write programs.
  - `runId` is the run, for `listen-fire runs show`. It is `null` for a program that did not run: one skipped, which is not judged; one whose run the kit could not read back (it printed no JSON, or ran past its limit), which is a failure; one whose fake could not start, which is a failure; or one that stopped before its run started, which is judged by the pass.
  - `failures` says what went wrong, judged by what reached the fake: for example a failed clean run, a run that says it wrote when no write reached the vendor, a result that differs from the clean run, a write sent again after a server error, or a wait shorter than the vendor asked for. `ok` is true when it is empty, false when it is not, and `null` for a program that was skipped, because it was not judged.
  - `note` says what a passing program did under the trouble (`waited 1.0 s, as asked`, `gave up after 4 tries, 2.1 s`, `1 try, error names the connection kit_test`, `gave up after 5 tries, 10.7 s, before the run started`), or why it was skipped (`skipped: its clean run failed`). It is `null` otherwise.
- `used` is there only when a declaration of `lf.kit` changed what the kit typed, read or judged. It lists each one as `{ "declared", "says" }`, and the text report shows each `says` on a line of its own. `declared` names the declaration: `credential.answers` for an answer that held `{baseUrl}`, `kindByBody` for requests told by their JSON body, `where` for each record type the read programs read with a filter, and `neverPages` for the record types declared never to page.

## `listen-fire modules test <module folder> --live --json`

This reads once from the real system and prints `{ "module": "@lf/airtable", "answers": 8, "writtenTo": "…/kit-shapes.json" }`: how many answers it recorded, and the file of their shapes. It writes no `kit-report.json`. A later `modules test` checks the fake against that file: alone when the module declares no description of the vendor, and on top of the description when it declares one. Its exit codes are those of `modules test`; a vendor address the kit cannot reach exits 2. Only the JSON goes to stdout: the questions about your account, and the reminder to read the file before you commit it, go to stderr.

## `listen-fire credential list --json`

`{ "credentials": [{ "name", "module", "binding", "declaredCredential", "kept", "expiresAt" }] }`. It never prints a secret value.

- `binding` is `install`, `credential` or `legacy`.
- `declaredCredential` is set when `binding` is `credential`.
- `kept` is the secrets file path, `environment`, or both.
- `expiresAt` is a token's expiry, or `null`.
