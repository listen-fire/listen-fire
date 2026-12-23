# Module state

A module that talks to Google Drive needs to remember where it stopped reading, and a module that signs requests needs to remember the last number it used. A module built with the module kit can keep that: keys with JSON values, kept by `listen-fire`, or by a program that runs listen-fire in its own Node process, between calls and between runs. This page says what a module declares to get it, when a call gets it, what limits it has, where it is kept and how an operator reads and deletes it.

This page carries no version number of its own. It describes `listen-fire` from the release that ships it, for a module built with a module kit from the same release. The adapter protocol describes `ctx.kv` under [Serving a module](adapter-protocol.md#serving-a-module) and components under [A module as a WebAssembly component](adapter-protocol.md#a-module-as-a-webassembly-component).

- **Who reads this:** a module author, an operator, and anyone building another host for components.
- **Not a place for secrets.** Values are stored as the module gives them, not encrypted. A copy of the project's database carries them, and `listen-fire modules state list <credential>` shows every value to whoever runs it. Keep a token in the credential, not in state.
- **One state for each credential and module.** Two credentials of one module have two states, unless two entries hold the same state id. Two modules on one credential do not see each other's keys.
- **Signing in again deletes the state.** For a credential that signs in with OAuth, `listen-fire credential update <name>` signs in again unless you add `--no-reauthorize`, and a new sign-in deletes the credential's state. `listen-fire credential update <name> --no-reauthorize` edits the fields and keeps the state. [The state id](#the-state-id) has the rest.

## What a module declares

A module says it keeps state in its `package.json`:

```json
{ "name": "@acme/cursor", "lf": { "component": "dist/cursor.wasm", "capabilities": ["state"] } }
```

- Absent, or `[]`, means the module keeps no state. Such a module is built and run exactly as before.
- The module kit builds a module that declares `"state"` against a different world, `adapter-component-state`. The world adds the interface below and exports `lf:module/scoped-adapter@0.1.0` where other modules export `lf:module/adapter@0.1.0`. A component exports one of the two, never both.
- A module's package and its component must agree. `listen-fire` reads what the component imports. When it differs from `lf.capabilities`, `check`, `add`, `publish` and `modules show <folder>` refuse the module (`check` starts the text with `external "{name}": `): `module "{name}" declares capabilities [{declared}] in its package, but its component imports [{imported}]: rebuild it with the module kit, or correct lf.capabilities`.
- A component that imports the handle and also exports `lf:module/adapter@0.1.0` is refused: `the component imports lf:module/call-scope@0.1.0 and also exports lf:module/adapter@0.1.0; a module that keeps state exports only lf:module/scoped-adapter@0.1.0`.
- `listen-fire modules show <module>` says `keeps state: yes, per credential, in this project's database (listen-fire modules state list)` for such a module, and `"keepsState": true` with `--json`.
- The installed manifest records `"capabilities": ["state"]`, and only when the list is not empty.

## What the module is given

For each call, `listen-fire` makes one handle and gives it to the component. The handle is the object whose functions (`get`, `set` and the rest) read and write the state, and the kit makes `ctx.kv` from it. The handle ends when the call ends, or when the call runs past the project's `callTimeout` (set in `lf.yaml`, 600 seconds unless the project sets another).

```wit
interface call-scope {
  record state-entry { key: string, value: string }
  record state-page { entries: list<state-entry>, next: option<string> }
  resource call-ctx {
    get: async func(key: string) -> result<option<string>, string>;
    set: async func(key: string, value: string) -> result<_, string>;
    delete: async func(key: string) -> result<_, string>;
    entries: async func(prefix: string, after: option<string>) -> result<state-page, string>;
    compare-and-set: async func(key: string, expected: option<string>, value: string) -> result<bool, string>;
  }
}

interface scoped-adapter {
  use call-scope.{call-ctx};
  handle: async func(cx: call-ctx, tenant: string, envelope: string) -> string;
}

world adapter-component-state {
  import host;
  import wasi:http/types@0.3.0;
  import wasi:http/client@0.3.0;
  import wasi:clocks/monotonic-clock@0.3.0;
  import wasi:random/random@0.3.0;
  import call-scope;
  export scoped-adapter;
}
```

- **Values are JSON text.** The module kit turns `ctx.kv`'s values into text and back, so a module author never writes this.
- **`expected: none`** in `compare-and-set` means "the key is unset". The call writes only when the key holds exactly that value, compared as JSON, and answers whether it wrote.
- **`entries`** answers the entries whose key starts with `prefix`, in the order the keys were first written. Writing a key again does not move it. `after` is the `next` of the page before, and `next` is none on the last page. A page stops before the entry that would take it past 1,048,576 bytes. A page that holds nothing yet takes that entry anyway.
- **After the call.** A handle a module keeps and uses after its call is answered `this call has ended`. When a call runs past `callTimeout`, the handle is closed at that moment, and a function the module starts afterwards is refused with the same text. A function already under way at that moment may finish. At most 16 of one call's functions are under way at once, and the rest wait their turn. A function still waiting when the call ends is refused with the same text, whether it waits for its call's turn or the process's; a write that has reached the store's own calls may finish.
- **Which state.** `listen-fire` makes the handle for one state: the one for the credential the call carries and the module that is running. No function of the handle takes the name of a state.

## When a call gets state

What a call may do with state depends on what the call is and where it is made. This is the table `listen-fire` holds, by the method the call names:

| The call | What it may do with state |
|---|---|
| any call made while an arrival is judged, a listen listing its records again because of a delivery included | nothing |
| `resolveEntity`, `getFieldValue`, `getRelated`, `iterateRelated`, `iterateRelatedPage`, `readRecord`, `createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`, `invokeFieldFunction`, `invokePlugin`, `resolveFileRef` | read and write |
| `listEntryPoints`, `describe`, `edgesFrom`, `listEventTypes`, `describeOpaqueId`, `translateFilter`, `getDedupRules` | read |
| `checkInbound`, `preprocessInbound`, `awaitKeys`, `refreshCredential`, `manifest`, `ensureEventSubscription`, `removeEventSubscription`, `refreshEventSubscription`, `poll` | nothing |
| any other method | nothing |

- **An arrival is judged before any run exists.** A listen's filter that calls a function is judged on each inbound request, replayed delivery and poll answer, and the arguments it hands the function come from outside. That call gets nothing.
- **A delivery can make a listen list its records again.** When a delivery says that the records a listen watches have changed, `listen-fire` lists them again as it handles the delivery. The module calls of that listing get nothing, and so does a function its filter calls.
- **Two texts refuse these calls.** A call of the read, or read and write, rows made while an arrival is judged is refused with `module state is not lent while an arrival is judged`. A call of the nothing rows, such as `checkInbound` and `poll`, is refused with `module state is not lent to a "{method}" call`.
- **Read and write needs a run.** A call of the read and write row made inside a run may read and write. Made by a command outside any run, it may only read, and a write is refused with `module state is read only in a "{method}" call`. A listen that lists its records again as `listen-fire` opens, or on its clock, does so outside any run.
- **`check` and `catalog` give reading only.** `listen-fire check` opens the state store read only, and a write in a `check` call is refused with `module state is read only in a "{method}" call`. The commands that describe modules for a catalog do the same, so a module whose description reads its state is described alike by each: `catalog`, `catalog <address>`, `upgrade` and the language server (`lsp`). Each call reads the state of the credential it carries.
- **An inbound request, a replayed delivery, a subscription and a poll get nothing.** A module that needs a value in one of them cannot get it from state.
- **A call that carries no credential** has no state.

## Refusals

Every refusal reaches the module as an error whose message is this text, with `{…}` filled in. An error the module does not catch fails the call with that message.

| When | Text |
|---|---|
| the call gets no state | `module state is not lent to a "{method}" call` |
| a call of the read, or read and write, rows is made while an arrival is judged | `module state is not lent while an arrival is judged` |
| a write in a read only call | `module state is read only in a "{method}" call` |
| the call carries no credential | `this call carries no credential, so it has no module state` |
| the credential has no state id | `credential "{name}" has no state id, so it keeps no module state: listen-fire credential update {name} gives it one (a credential from the environment sets LF_SECRET__{NAME}__LF_STATE_ID)` |
| the command that made the call opens no state store, or the project's store cannot keep state (see below) | `this command keeps no module state` |
| the handle is used after its call | `this call has ended` |
| a call writes too often | `this call made 1000 writes to module state, the most one call may` |
| a call reads too often | `this call made 10000 reads of module state, the most one call may` |
| a key is empty or too long | `a module state key is 1 to 512 bytes; this one is {n}` |
| a prefix is too long | `a module state prefix is at most 512 bytes; this one is {n}` |
| a cursor is too long | `a module state cursor is at most 64 bytes; this one is {n}` |
| a value is too long | `the value of "{key}" is {n} bytes; a module state value may be at most 262144 bytes` |
| an `expected` value is too long | `the expected value of "{key}" is {n} bytes; a module state value may be at most 262144 bytes` |
| a value is not JSON | `the value of "{key}" is not JSON` |
| a value nests too deep | `the value of "{key}" is nested more than 128 levels deep; a module state value may nest at most 128` |
| one state would be too large | `this credential's state for {module} would hold {keys} keys and {bytes} bytes; one state may hold 10000 keys and 16777216 bytes` |
| one module's share would be too large | `{module} would hold {bytes} bytes of this tenant's module state; one module may hold 67108864` |
| the tenant's total would be too large | `this tenant's module state would hold {bytes} bytes; it may hold 268435456` |

A project whose store cannot keep module state still runs. A store module is one such store, and a Postgres database that has not been set up with the current built in Postgres store is another. A module that asks for state in such a project gets `this command keeps no module state`.

- **Commands that open the state store to write:** `run`, `resume`, `runs rerun`, `listens` when it replays, `drain` and `serve`. When the store cannot keep state, each prints one line to stderr: `listen-fire: module state is not kept: {why}`. `{why}` is `the store module "{name}" keeps no module state`, or, for a Postgres database without the tables, ``this database's lf schema has no module state tables: set the store up with `listen-fire connect store=@builtin/postgres` (it creates and migrates the schema)``.
- **Commands that open it to read:** `check`, `catalog`, `upgrade` and `lsp`, which print `listen-fire: module state is not read: {why}` in the same case, and `modules state list`, which fails with `{why}`.
- **Commands that open it to delete:** `modules state delete`, `credential update` and `credential delete`.
- **Every other command that calls a module opens no state store**, `connect` and `modules show` among them. A module's state call there gets the same text, `this command keeps no module state`.

## Limits

| Limit | Value |
|---|---|
| A key | 1 to 512 bytes |
| A value | at most 262,144 bytes (256 KiB), valid JSON, nested at most 128 levels |
| One state (one credential, one module) | 10,000 keys and 16,777,216 bytes (keys plus values) |
| Writes in one call (`set`, `delete` and `compare-and-set`, counted whether or not they wrote) | 1,000 |
| Reads in one call (`get` and `entries`) | 10,000 |
| One call's functions under way at once | 16 |
| One call's functions waiting for a turn | 256; the next is refused with `more than 256 module state calls are waiting in this call` |
| One module's share of a tenant (one store's state: a SQLite file, or one team's rows in Postgres) | about 67,108,864 bytes (64 MiB) |
| A tenant's total | about 268,435,456 bytes (256 MiB) |

A key, a prefix, a value and an `expected` value are measured before anything reaches the store, and so is a cursor, at most 64 bytes. In one `listen-fire` process, at most 4 module state functions reach the store at once, whatever module or call made them.

The two totals are "about" because `listen-fire` does not lock the whole tenant while it writes: when several states are written at the same moment, each may pass the total by at most one value. One state's own limits are exact.

## The state id

State is kept under the credential's state id and the module's package, such as `@lf/google-drive`. The id, not the credential's name, finds the state, so renaming a credential keeps it.

- **`credential add` makes the id.** It is a random lower case uuid, written into the entry as the field `lf_state_id`.
- **Editing a credential that has no OAuth sign-in keeps the id.** `credential update` of a static field changes nothing about the state.
- **Signing in again makes a new id and deletes the old id's state.** For a credential that signs in with OAuth, plain `listen-fire credential update <name>` signs in again, so run it with `--no-reauthorize` to edit the fields and keep the id and the state. A new sign-in can be a different account, and one account's state is no use to another. `credential update` of an entry that has no id gives it one; it deletes nothing.
- **An entry with no id is refused by name**, with the text above, when a module asks for state.
- **A credential from the environment** carries the id as one more variable: `LF_SECRET__<NAME>__LF_STATE_ID`. `listen-fire` makes no id for it, so you choose the value, and `credential delete` does not delete that state: `modules state delete <id>` does.
- **To find an id,** run `listen-fire modules state list`: each line has the id beside the credentials that reach it. The id is also the `lf_state_id` field of the entry in the secrets file, and `credential list` does not show it.
- **A module may not declare a credential field of that name.** `listen-fire` keeps it for itself, and a module's own answer to a credential update cannot change it.
- **A module may not declare a setting named `lf_state_id`** (in any case). `listen-fire` refuses such a module by the setting's name. The id is never sent among a call's settings.
- **A credential update from an earlier sign-in is not written.** A call can answer a refreshed credential after the entry was signed in again. The entry then holds a state id that differs from the one the call was sent with, and `listen-fire` drops that update and says so in one line. An entry that had no id when the call was sent, and was given its first one meanwhile, still takes the update.
- **`credential delete` deletes the state under the credential's id,** for every module that kept state under it, in this project's store only.
- **Two entries that hold one id share the state.** This happens when an entry is copied by hand. Deleting one of them keeps the state, and deleting the last holder deletes it.
- **Another project that uses the same secrets file has its own state database.** Deleting a credential in one project does not delete its state in the other.

## Where it is kept

State lives in the project's database, in two tables, the same in both databases. A tenant is the set of rows one store was opened for: a SQLite file holds one, and Postgres holds one for each team.

| | SQLite | Postgres |
|---|---|---|
| Where | `.lf/state.db` by default, or the file named by the `path` setting of `store=@builtin/sqlite` | schema `lf`, set up by migration 20 |
| Keys and values | `module_state` | `lf.module_state` |
| Counts for each state | `module_state_usage` | `lf.module_state_usage` |

- `module_state` has one row for each key. `module_state_usage` has one row for each state, with its key count and its bytes, and the limits are checked against it.
- A write is one transaction. Two writers of one state take turns.
- Postgres rows carry the tenant the store was opened for, and the tenant totals count only that tenant's rows.
- Values are stored exactly as given. They are not encrypted, so anyone who can read the database can read them, and a copy of the database carries them.
- With `--ephemeral`, a command keeps its state in a temporary file, and it is gone when the command exits.

## For the operator

```
listen-fire modules state list [<credential or state id>] [--json]
listen-fire modules state delete <state id>
```

With no argument, `list` shows one line for each state: its id, the module, the credentials that reach it, and its size.

```
$ listen-fire modules state list
9b1f0c2e-3d4a-4e0b-8c1f-5a6b7c8d9e0f  @lf/keeper  k1  1 keys, 6 bytes
```

- A state no credential reaches shows `no credential reaches it` where the names go.
- Nothing kept in a SQLite file, or no SQLite file yet, shows `no module state is kept here`, and `{"states":[]}` with `--json`. A Postgres database without the tables fails with the text shown above for `{why}`, and a store module fails with `the store module "{name}" keeps no module state`.
- With `--json`, `{"states":[{"stateId":…,"module":…,"credential":…,"keys":…,"bytes":…}]}`. `credential` is the names of the credentials that reach the state, joined with ", ", and null when none reaches it.

With a credential's name or a state id, `list` shows every key and value: `<module>  <key>  <value>`, one line each, or `{"entries":[{"module":…,"key":…,"value":…}]}` with `--json`. An operator can read every value this way. A module chose its keys and values, so `list` prints control characters, line breaks and characters that print as nothing escaped, as `\u{a}`. A key or value then cannot add or hide a line. `--json` prints them as JSON.

```
$ listen-fire modules state list k1
@lf/keeper  reads  1
```

`list` never creates the database or its tables. A credential that has a state id but no state prints nothing, or `{"entries":[]}` with `--json`, and succeeds. A name that is neither a credential nor a state id is refused: `no credential is named {which}, and no module state has that id`. A credential with no id is refused: `credential "{which}" has no state id, so it keeps no module state`.

`delete` removes everything kept under that id: the state of every module that kept state under it, in this store's own tenant (on Postgres, another tenant's rows with the same id stay). It says how many keys it removed:

```
$ listen-fire modules state delete 9b1f0c2e-3d4a-4e0b-8c1f-5a6b7c8d9e0f
deleted the module state 9b1f0c2e-3d4a-4e0b-8c1f-5a6b7c8d9e0f (1 keys)
```

A state whose keys were all deleted still has a row of counts, and `delete` removes it and says `(0 keys)`. An id with nothing at all under it is refused: `no module state has the id {id}`. `listen-fire credential delete` runs the same delete for its credential's id, unless another entry holds that id. When it cannot, it says which state is left and the `delete` command to run.

`listen-fire remove <module>` deletes every state kept for that module, under every credential, before it removes the module:

```
$ listen-fire remove @lf/keeper
deleted 2 states kept by @lf/keeper (2 keys)
removed @lf/keeper 0.1.0 from lf-modules/ and lf.lock
```

- **The state goes first.** If it cannot be deleted, `remove` changes nothing: `lf.lock`, the module's folder and the settings files stay as they were, it exits with a failure, and it says `@lf/keeper's module state could not be deleted ({why}). Nothing was removed.`
- **A module that declares no state never makes `remove` open the store.** What a module declares is read from its manifest in `lf.lock`.
- **A store that holds no module state** (a store module, a Postgres database not yet set up for it) has nothing to delete, and `remove` goes on without a line about state. A SQLite file that does not exist is not made. A SQLite file that exists without the module state tables is opened and the tables are created, then nothing is found to delete.
- **A listen-fire built without the `wasm` feature** (the light build) has no module runtime and cannot open what another build kept. It refuses to remove a module whose locked manifest declares state, before anything changes: `@lf/keeper's module state could not be deleted (this listen-fire was built without the `wasm` feature, so it has no module runtime and cannot delete the module's state; a listen-fire with the module runtime (the full build) removes it). Nothing was removed.` A module that declares no state is removed as in any build.
- **A module added again under the same name starts with no state.**
- **A module that fills a role is lent no state in this release**, so `remove` deletes none for it.

`listen-fire update` between two versions that both declare state leaves the state under its id: `modules state list` still shows it. A new version of a module reads what an older version wrote, so a version that changes the shape of a value has to read the old shape too.

An `update`, or an `add` of another version of a module already in `lf.lock`, that moves it from a version declaring state to one that does not deletes the state first, by the same delete and with the same rules as `remove`: if it cannot, nothing changes (`@lf/keeper's module state could not be deleted ({why}). Nothing was changed.`, or `… Nothing was added.`), and the module is not opened when the version it leaves declared none. It prints the same line, `deleted 1 state kept by @lf/keeper (1 key)`, before the line saying the module moved. `update --dry-run` deletes nothing.

## The Node host

A product that runs listen-fire inside its own Node process runs a module that keeps state too, with the same limits and the same refusal texts as `listen-fire`. Say each customer of the product connects Google Drive: the first run stores the ids of the files the customer picked, and the second run starts from them. When the customer signs in with another Google account, those ids are deleted with the old sign in.

`@listen-fire/embed` does all of this by default. This section says what it does, and what a host built straight on `@listen-fire/module-kit` must do itself.

### What `@listen-fire/embed` does

- **The store.** `createEmbeddedHost({ moduleState })` takes the store. Without one, state lives in memory and is gone when the process exits.
- **The state id.** Every `connect` with a credential gives the connection a state id, written into the stored credential as `lf_state_id`. A module's run reads it from there, and the module never sees it.
- **Which connect keeps the id.** The table says what each `connect` does with the state.

| You connect | The connection gets | The old values |
|---|---|---|
| a static credential again, over a live connection of the same module (a rotated key) | the same id | kept |
| a static credential after `disconnect`, or over a connection of another module | a new id | deleted |
| an OAuth credential (a new sign in), always | a new id | deleted |

- **Old values are deleted after the new credential is stored,** under every module of the tenant, as `listen-fire` deletes a state id, unless another connection of the tenant holds the same id. A module that is no longer registered needs nothing: the delete names only the id. When deleting fails, `connect` rejects with `deleting the module state under state id "{old id}" failed: connection "{name}" stands, and the old values were not deleted`. The new connection stands and starts empty. The old values stay under an id nothing reaches. A run already under way at the new sign in can still write under the old id after the delete, and nothing deletes those values again except deleting the module's states with `deleteModuleState` (see [A host built on the module kit](#a-host-built-on-the-module-kit)).
- **`disconnect` deletes the connection's values first,** unless another connection of the tenant holds the same id, or the connection's module is registered and keeps no state. When deleting fails, `disconnect` rejects with `deleting the module state under state id "{old id}" failed: connection "{name}" stays, and its values were not deleted`. The connection stays, and calling `disconnect` again retries.
- **A connection made by an earlier release** gets its id the first time a module that keeps state is loaded on it. It needs no reconnect and no new sign in, and its other credential fields stay as they are. When the vault's write fails, calls that need state are refused with the "has no state id" text below, one warning names the connection, and the next load tries again.
- **Several processes** may share one vault. A `connect` made by any of them reaches the others at their next run: each run reads the record's version, and a process that finds it changed stops using the credential it remembered. A token refresh the process stored itself does not count as a change. A run already under way finishes on the credential it started with. Two processes that give one older connection its id at the same moment end with one id, and no values are kept under the other.
- **Where each call comes from.** A call a run makes is in that run. A call that judges a delivery is in an arrival. A call that builds the catalog is in a command. A delivery that reaches a host whose catalog is not built yet builds it inside the arrival, so that call is in a command and a module may read its state there; nothing it reads reaches the sender. [When a call gets state](#when-a-call-gets-state) says what each gets.

### What your program supplies, and must not do

- **Values are not encrypted, and the store is not a place for secrets.** The module gives your store JSON text and your store keeps it as it is. Keep a token in the credential.
- **The store,** which counts and checks the limits itself: [The store](#the-store) below. `memoryModuleState()` and `postgresModuleState()` are two the kit ships.
- **A vault whose `writeBack` honours the version it is given:** it writes only when the record is unchanged since that version, and answers `conflict` otherwise. That is how two processes end with one state id. `createMemoryVault()` does this; a vault of your own must, and `writeBack` must answer `written` with the new record's version, because the host uses it to tell its own writes from another process's.
- **A store whose errors stay with your program.** When a store call throws, the module is answered `the module state store failed`, and the error's own text goes to the `log` given at load, as an error. A `StateRefusal` the store throws is answered to the module in its own words, and so are the limits.
- **A store whose calls end.** A call's turn at the store is held until the store answers, even after the module was answered at its time limit, so a store call that never ends holds one of the process's four turns for good. The kit's Postgres store bounds each lock wait; bound the rest with the pool's `statement_timeout` (see [The Postgres store](#the-postgres-store)).
- **Keep `lf_state_id` in the credentials your vault stores, lists and edits.** Copying a credential with it to another connection makes the two share state.
- **Never name `lf_state_id` in a credential you pass to `connect`, in any letter case.** The host makes the id, and `connect` refuses the credential: `the credential for connection "{name}" names lf_state_id, which this host makes itself`.
- **`moduleHost` cannot supply the store.** Pass it as `moduleState`.

### The store

The store is an object with five calls. Each names the tenant, the state id and the module as `at`: `{ tenant, stateId, module }`.

| Call | Does |
|---|---|
| `get(at, key)` | the value's text, or `undefined` |
| `entries(at, prefix, after)` | one page of keys that start with `prefix`, in the order they were first written, after the cursor `after` |
| `write(at, { key, value, only, limits, ended })` | one change to one key, checked against `limits` in the same step; `value: undefined` removes the key |
| `deleteState({ tenant, stateId, ended })` | every key and count under the state id, in every module of the tenant |
| `deleteModule({ tenant, module, ended })` | every key and count of the module in the tenant, under every state id |
| `boundsCalls()`, optional | whether the database ends a call that runs too long; the check fails a store that answers false |

**A write whose call has ended is not sent.** `ended` is a function that answers whether the call the write or delete serves has ended. The store asks it as late as it can, right before it sends the write to its database, and when it answers true sends nothing and throws `new StateRefusal(CALL_ENDED)`. The wrapper asks it too, before it calls the store, but a store that waits first (for a connection, or for its setup) must ask again after the wait. A write already sent is the database's: it may commit after the module was answered. A write or delete made outside any call, such as a delete at `disconnect`, is handed an `ended` that always answers false.

**A write is one step, and the store does the counting.** The kit keeps no counts. Two hosts that each counted beside the store, in calls of their own, would drift apart once they share it. So `write` reads the key, checks the limits and writes in one step that no other write to the same state can enter, and answers what it did:

- `{ kind: 'written' }`. A removal of a key that is not there is written, and leaves no state behind.
- `{ kind: 'changed', current }` when `only` is given and the key does not hold exactly the text `only.expected` (`undefined` is unset). Nothing is written. The kit compares JSON itself, so a module's `compareAndSet` whose expected value is spelled otherwise makes one more write, with the stored text.
- `{ kind: 'refused', limit: 'state', keys, bytes }` when the state would hold more than `limits.stateKeys` keys or `limits.stateBytes` bytes. This is checked on every write that sets a value, one that makes the state smaller too.
- `{ kind: 'refused', limit: 'module' | 'tenant', bytes }`, checked only when the write grows the state: the module's bytes across its states in this tenant, then the tenant's across its modules.

A refused or changed write changes nothing. A size is the UTF-8 bytes of the key plus those of the value. A store whose database has no transactions must still make a write one step, or it fails the check below.

**Pages.** A page holds at most 1,048,576 bytes, unless its first entry alone is larger. `prefix` is text, not a pattern: `%` and `_` are themselves. A cursor is a decimal number, as `listen-fire` reads one, and a listing by its cursor neither skips nor repeats a key that stays while others are removed. A store refuses any other text with `throw new StateRefusal(notACursor(after))`. The kit keeps only the entries that start with the prefix, and answers a page over 1,048,576 bytes as a store failure.

**The guarantee.** With a store that passes the check, what a state counts is what it holds, whatever writes and deletes race, from one process or several. One state's limits are exact. A module's and a tenant's totals may each be passed by one value for each write in flight to another state, as in `listen-fire`. Writes a module starts without waiting for each other may land in either order.

**The check.** `checkModuleStateStore({ open, rounds })` drives the store through every rule above and answers `{ found, notChecked }`: `found` is what it found wrong, an empty list when nothing, and `notChecked` names a property it could not check, as when the store has no `boundsCalls()`. A store passes when `found` is empty; read `notChecked` too. Among them: a conditional write is held to every limit; a replacement that grows is held to the totals; a state's own bytes count toward the totals; a removal in one tenant leaves the same key of another; a write or delete whose call has ended is not made; and a store whose `boundsCalls()` answers false is reported. It calls `open` twice and uses the two stores as two processes, so give each its own connection, as `postgresModuleState` over two pools. It writes under tenants of its own and deletes them after, and reports a delete that failed then. Run it against your store before it serves a module.

### The Postgres store

`postgresModuleState({ connect, schema })` is the kit's store over Postgres. `connect` lends one connection and takes it back: your pool's `connect`, as it is, `() => pool.connect()`. The store releases each connection after its one statement. Lend a connection that no other caller uses until it is released: a connection lent twice would queue the second statement behind the first, and it would be sent after its call's `ended` was asked. `schema` is lower case letters, digits and underscores, `lf_module_state` by default; a name Postgres reserves, such as `user`, works, and one starting `pg_` or `information_schema` is refused. The kit has no Postgres driver of its own.

- **Tested on Postgres 16.** The write and the deletes are procedures that commit, so each `CALL` must run on its own, outside any transaction. A pooler in transaction mode, or a driver that sends several statements as one implicit transaction, is not supported. Older versions of Postgres and poolers were not tested.
- **Setup.** The first call of a store checks for its tables (their columns too) and routines, and makes what is missing, under an advisory lock, so several processes may start at once. Each lock setup waits on is given up after 2 seconds: that call is refused as busy, and the next call tries setup again. A setup that still does not find everything after three tries fails with `module state's setup ran 3 times in the schema {schema}, and its tables and routines still do not read ready`. A table of the store's name with other columns fails setup with `module state cannot use the table {schema}.{table}: it lacks the columns module state keeps; drop it, or give postgresModuleState another schema`. When a call finds the tables or routines gone (a schema dropped, a setup rolled back), that call fails and the next one sets up again. It needs a database whose encoding is UTF8, and a role that may create the schema the first time.
- **A write whose call has ended.** The store asks `ended` after setup and after it holds a connection, right before it sends. So a write that waited for setup, or for a connection of a busy pool, past its call's end is never sent, and its connection goes back unused.
- **The tables.** `module_state` has one row for each key. `module_state_usage` has one row for each state, with its key count, its bytes and the place the next new key gets.
- **A write** is one call of the procedure `write_v1`. It locks the state's usage row, reads the key, checks the limits and writes in one transaction, and rolls back a refusal, a changed answer and a removal of nothing.
- **A delete** locks the usage rows of the states it deletes, then removes their keys and rows in one statement. A state made after the lock is left whole for the next delete.
- **Round trips.** Each call is one statement: one for a `get`, a page, a write and a delete. A module's `set`, `delete` and `compareAndSet` are one write each, and a `compareAndSet` whose expected value is spelled otherwise is two. The first call of each store object adds one statement when the tables are there, and three when it makes them.
- **Never inside your transaction.** Lend a pool's connections. A write or a delete made on a connection inside a transaction you opened is refused, and changes nothing: `module state was called inside a transaction the caller opened: …`. A `get`, a page, and the first call's setup are not refused there: they run inside your transaction, and a setup your rollback undoes is made again after one call fails.
- **Bounds.** Each lock wait is at most 2 seconds. That is for each wait, not for each call: a delete waits on each state's row in turn (one delete over eight rows held one after another waited 14.6 seconds). A function cannot bound the statement it runs in, so set a `statement_timeout` on the pool: without it a slow call holds its turn of the process for as long as the database takes. The check reports a pool whose `statement_timeout` is 0. Set a client side timeout too, for a database that stops answering.

What each database error becomes:

| Error | Becomes |
|---|---|
| a lock wait past 2 seconds (`55P03`), a statement timeout or cancel (`57014`), a serialisation failure (`40001`), a deadlock (`40P01`) | a refusal the module reads: `the module state store was busy and changed nothing; try again` |
| a cursor that is not one (`LFC01`, raised by the page function) | the refusal `"{cursor}" is not a cursor this module state gave` |
| a call inside your transaction (`2D000`) | an error that says so, which the module reads as `the module state store failed` |
| a lost connection, and any other | the error itself, logged; the module reads `the module state store failed` |

### A store of your own

A store of your own, the hosted platform's among them, must:

- answer the five calls as [The store](#the-store) says, and pass `checkModuleStateStore` with its two stores on separate connections;
- make each write one step that checks the limits and writes, and change nothing when it refuses;
- ask `ended` right before it sends a write or a delete, after any wait of its own, and send nothing when it answers true;
- bound every call, a wait on a lock included, because a call that never ends holds one of four turns of the process;
- throw `StateRefusal` only for what the module should read, and anything else as an ordinary error, which the host logs.

`listen-fire` does not call the kit's statements: its own store keeps the same rules in Rust.

### A host built on the module kit

A host that loads components with `loadComponentModule` or `loadComponentBytes` supplies what `@listen-fire/embed` supplies:

- **At load,** `declared: { package, capabilities }`, taken from the module's `package.json`. A component whose imports differ from `capabilities` is refused with the text in [What a module declares](#what-a-module-declares). A name other than `state`, `files` and `models` is refused: `lf.capabilities names "{x}", which this module-kit does not lend (it lends: state, models, and files when the host is given a file store (fileStore))`. A component that declares `models` is refused at load without `moduleHost.models`.
- **The store,** wrapped with `limitedModuleState(store)`, and the wrapped one handed to `adapterInProcess` as `moduleState`. The wrapper checks what a module sends before the store sees it, makes the refusal texts from the store's answers, and keeps no counts: the store does.
- **The call's origin,** by running the call inside `inCallOrigin({ kind: 'run', runId } | { kind: 'arrival' } | { kind: 'command' }, call)`. A call made outside one is refused: `this host did not say where the "{method}" call is made, so it lends no module state`. An origin of another kind is refused by `inCallOrigin`, by name.
- **A state id** in the field `lf_state_id` of each credential, new for each sign in and never used twice.
- **Deleting.** The wrapper's `deleteState({ tenant, stateId })` deletes one credential's state under every module, and answers how many keys it deleted. `deleteModuleState({ tenant, module })` deletes every state kept for a module under every credential, and answers how many keys and states it deleted. Call `deleteModuleState` for each tenant before a module is removed, or updated to a version that declares no state, and stop loading the module only when it succeeds. A Node host has no `remove` command, so nothing else deletes. Call `deleteState` when a credential ends.

### Refusals only the Node host gives

| When | Text |
|---|---|
| the host did not run the call in an origin | `this host did not say where the "{method}" call is made, so it lends no module state` |
| the credential has no state id | `credential "{name}" has no state id, so it keeps no module state: the host that keeps the credential gives it one, in its field lf_state_id` |
| the host gave no store | `this host keeps no module state` |
| the module's handle is of another version | `imports lf:module/call-scope at version {v}, and this host lends it at version 0.1.0 (the one module-kit's world imports): build it against the module-kit this host is from` |
| a call runs past the time limit | `module "{name}" did not answer "{method}" within {seconds}s` |
| a key holds U+0000 or a lone surrogate, which a Postgres text column cannot keep | `a module state key may not hold U+0000 or a lone surrogate` |
| the store gave up on a write and changed nothing (a lock or statement timeout, a serialisation failure or a deadlock, in the kit's Postgres store) | `the module state store was busy and changed nothing; try again` |
| the store failed in any other way | `the module state store failed` |

A prefix or an `expected` value that holds U+0000 or a lone surrogate is not refused: no key can start with it or hold it, so the page is empty and the compare is false.

### The time limit

Every call to a component in a Node host has a time limit of 300 seconds, for a module that keeps state or not. Set another with `callDeadlineMs` when loading, a whole number of milliseconds from 1 to 2,147,483,647. A call that runs past it fails with the time limit's text above, and its handle closes at that moment. Node cannot interrupt a module that never waits: it holds the host for as long as it computes, and from the limit on its handle refuses what it starts and its answer is the limit's, not the module's.

A store call still running at the limit is answered `this call has ended` at the limit. Nothing the call started makes a new store write after it, a `compareAndSet`'s second write included, and the store is told the call ended, so a write still waiting inside it is not sent. The store call itself runs on: its turn is given to another call only when the store answers. A write already sent to the database is the database's, and may commit after the module was answered. So a write the module was told ended, or told failed because the connection was lost, may still have landed: read the key again before relying on it.

### One copy of a module serves every tenant

A module's one loaded copy serves every tenant and connection that uses it. The host hands each call only its own connection's state, but what a module keeps in its own memory, or does across two calls at once, is the module's. An embedder that needs more loads its own copy of the module per tenant.

### `serve-module`

`serve-module` serves a module's own code as a process. It does not serve its component, and it keeps that module's `ctx.kv` in files, apart from the state on this page.

## Changes

- **The release that ships module state:** first version. An addition: a module that declares nothing, and a credential entry written before it, behave as they did. `credential add` now writes one more field, `lf_state_id`, into the entry.
- **The Node host:** a host built on `@listen-fire/module-kit` or `@listen-fire/embed` runs a module that keeps state, with a time limit of 300 seconds on every call.
- **The Node store counts:** the store an embedder gives checks the limits inside each write, and the kit keeps no counts. A store is now five calls (`get`, `entries`, `write`, `deleteState`, `deleteModule`) in place of the earlier five (`get`, `set`, `delete`, `entries`, `compareAndSet`) that the kit counted around, so a store written for the earlier calls must be rewritten. A write and each delete are handed `ended`, and a store sends nothing once it answers true. The kit ships `postgresModuleState`, which takes your pool's `connect`, and `checkModuleStateStore`. A key that holds U+0000 or a lone surrogate is refused. A state id is deleted under every module, so the delete failure texts of `connect` and `disconnect` no longer name a module.
