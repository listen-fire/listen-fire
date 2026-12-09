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
- A credential a program uses that is not in your secrets is a diagnostic with code `MISSING_CREDENTIAL`.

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
    "returned": { "value": "Hello, Ada!" } }],
  "redelivered": ["…"] }
```

- `entry` is `fired`, `resumed` or `rerun`. `status` is `completed`, `parked`, `failed` or `leaseLost`.
- `ok` is false when any run failed. `dryRunWrites` is an array only under `--dry-run`.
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
  "event": {…}, "chain": [ "…" ], "firedBy": { "run": "…", "at": "s0" }, "fired": [{ "run": "…", "function": "Decide" }], "writes": 0, "writeRecords": [ … ], "error": null, "returned": { "value": … }, "outcome": {…},
  "costMicrodollars": 0.0, "traceEntries": 0, "trace": [ … ],
  "parked": [{ "address": "…", "reason": "timer", "wakeAt": "…" }],
  "stranded": [{ "waitId": "…", "adapterType": "slack", "edge": "Interactions", "key": "C1:…", "at": "…", "says": "waiting on Interactions of slack C1:… — its record was deleted, so nothing will arrive; a race with a sleep is the way out" }],
  "attempts": [{ "attempt": 1, "status", "startedAt", "finishedAt", "writes", "writeRecords", "error" }],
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
- `returned` is what the program returned, in the forms listed under `listen-fire run` above. Every run records it, however it was started.
- `trace` is `null` when the run's store can't hand entries back, as with a store module over its wire. `traceEntries` is always the count.
- `parked` is what the run waits on now. It is empty unless `status` is `parked`.
- `stranded` lists each wait the run is parked on whose record was deleted, so nothing will arrive on it. It is empty unless `status` is `parked`. `key` is `null` for a record already gone when the wait opened. `at` is when the store found the wait parked on a deleted record ([stranded waits](contracts/stranded-waits.md)).
- `attempts` lists every attempt of the run, oldest first. The last is the latest, with the run's own `status`, `writes` and `error`. A run that was never rerun has one.
- Without `--json`, `listen-fire runs show <id>` prints text: the status and error, `fired by run <id> at <address>` and a `fired run <id> (<function>)` line for each run it fired (`(unknown: its row could not be read)` for one whose row cannot be read, and `fired runs could not be listed: <message>` when the list cannot be read), the event once (each record that arrived, with the fields its record type declares), a line for each write and each trace entry, what the run is parked on, and its attempts when there were several.

## `listen-fire runs rerun <run-id> [--force] --json`

This runs a failed run again as its next attempt and prints `{ "ok", "runs": [<run>], "redelivered": [], "attempt": 2 }`. The run has the same form as under `listen-fire run`, with `entry` `rerun`. It exits 1 when the attempt failed.

A failed run that a `fire` started has no listen, so it is rerun from the top on its saved arguments, its `firedBy` and its chain, after its function is checked again against the file as the project holds it now. When that function is gone or no longer takes those arguments, the rerun fails with the reason as an `{"error"}`.

A run that fires runs `fire` again when it is rerun: each `fire` statement starts a new run, and the runs the earlier attempt fired stand as they are.

When the rerun is refused, it prints `{ "ok": false, "runId", "refused", "error", "status", "attempt", "committedWrites", "firedRuns" }` and exits 1. `refused` is one of:

- `notFailed`: the latest attempt did not fail. `status` says what it is, and `attempt` which attempt it is. For a completed run, `error` is `run <id> succeeded on attempt <n>; nothing to rerun`.
- `busy`: another listen-fire process holds the run. `status` and `attempt` are `null`.
- `committedWrites`: the failed attempt committed writes, or the run fired runs, before it failed. `committedWrites` lists the writes in the same form as `writeRecords`, and `firedRuns` the ids of the runs it fired (both `[]` when there are none, `null` for the other refusals). `--force` reruns it anyway, and fires again.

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

## `listen-fire modules show <module> --json`

`{ "module", "kind", "description", "installedAs", "readOnly", "schema": { "source", "why"? }, "collections", "records", "writes", "listens", "credentials", "settings", "plugins", "connectNeeds", "protocolMinor" }`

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

## `listen-fire credential list --json`

`{ "credentials": [{ "name", "module", "binding", "declaredCredential", "kept", "expiresAt" }] }`. It never prints a secret value.

- `binding` is `install`, `credential` or `legacy`.
- `declaredCredential` is set when `binding` is `credential`.
- `kept` is the secrets file path, `environment`, or both.
- `expiresAt` is a token's expiry, or `null`.
