# Module state

A module that talks to Google Drive needs to remember where it stopped reading, and a module that signs requests needs to remember the last number it used. A module built with the module kit can keep that: keys with JSON values, kept by `listen-fire` between calls and between runs. This page says what a module declares to get it, when `listen-fire` lends it, what limits it has, where it is kept and how an operator reads and deletes it.

This page carries no version number of its own. It describes `listen-fire` from the release that ships it, for a module built with a module kit from the same release. The adapter protocol describes `ctx.kv` under [Serving a module](adapter-protocol.md#serving-a-module) and components under [A module as a WebAssembly component](adapter-protocol.md#a-module-as-a-webassembly-component).

- **Who reads this:** a module author, an operator, and anyone building another host for components.
- **What it is not:** a place for secrets. Values are stored as the module gives them, not encrypted. A copy of the project's database carries them, and `listen-fire modules state list` shows every value to whoever runs it. Keep a token in the credential, not in state.
- **What it is not, also:** state shared between credentials. Each credential has its own state for each module.

## What a module declares

A module says it keeps state in its `package.json`:

```json
{ "name": "@acme/cursor", "lf": { "component": "dist/cursor.wasm", "capabilities": ["state"] } }
```

- Absent, or `[]`, means the module keeps no state. Such a module is built and run exactly as before.
- The module kit builds a module that declares `"state"` against a different world, `adapter-component-state`. The world adds the interface below and exports `lf:module/scoped-adapter@0.1.0` where other modules export `lf:module/adapter@0.1.0`. A component exports one of the two, never both.
- A module's package and its component must agree. `listen-fire` reads what the component imports. When it differs from `lf.capabilities`, `check` and `add` refuse the module: `module "{name}" declares capabilities [{declared}] in its package, but its component imports [{imported}]: rebuild it with the module kit, or correct lf.capabilities`.
- A component that imports the handle and also exports `lf:module/adapter@0.1.0` is refused: `the component imports lf:module/call-scope@0.1.0 and also exports lf:module/adapter@0.1.0; a module that keeps state exports only lf:module/scoped-adapter@0.1.0`.
- `listen-fire modules show <module>` says `keeps state: yes, per credential, in this project's database (listen-fire modules state list)` for such a module, and `"keepsState": true` with `--json`.
- The installed manifest records `"capabilities": ["state"]`, and only when the list is not empty.

## What the module is given

For each call, `listen-fire` makes one handle and lends it to the component. The handle ends when the call ends, or when the call passes its time limit.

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
- **`entries`** answers the entries whose key starts with `prefix`, in the order the keys were first written. Writing a key again does not move it. `after` is the `next` of the page before, and `next` is none on the last page. A page ends after the entry that takes it past 1,048,576 bytes.
- **After the call.** A handle a module keeps and uses after its call is answered `this call has ended`. When a call passes its time limit, the handle is closed at that moment, and a function the module starts afterwards is refused with the same text. A write already under way at that moment may finish.
- **Which state.** The handle reaches one state: the one for the credential the call carries and the module that is running. It cannot name another.

## When state is lent

What a call may do with state depends on what the call is. This is the table `listen-fire` holds, by the method the call names:

| The call | What it may do with state |
|---|---|
| `resolveEntity`, `getFieldValue`, `getRelated`, `iterateRelated`, `iterateRelatedPage`, `readRecord`, `createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`, `invokeFieldFunction`, `invokePlugin`, `resolveFileRef` | read and write |
| `listEntryPoints`, `describe`, `edgesFrom`, `listEventTypes`, `describeOpaqueId`, `translateFilter`, `getDedupRules` | read |
| `checkInbound`, `preprocessInbound`, `awaitKeys`, `refreshCredential`, `manifest`, `ensureEventSubscription`, `removeEventSubscription`, `refreshEventSubscription`, `poll` | nothing |
| any other method | nothing |

- **`check` lends reading only.** While `listen-fire check` asks a module what it offers, every call that would write is read only instead, so checking a project never changes state.
- **An inbound request, a replayed delivery, a subscription and a poll are lent nothing.** A module that needs a value in one of them cannot get it from state.
- **A call that carries no credential** has no state.

## Refusals

Every refusal reaches the module as an error whose message is this text, with `{…}` filled in. An error the module does not catch fails the call with that message.

| When | Text |
|---|---|
| the call is lent nothing | `module state is not lent to a "{method}" call` |
| a write in a read only call | `module state is read only in a "{method}" call` |
| the call carries no credential | `this call carries no credential, so it has no module state` |
| the credential has no state id | `credential "{name}" has no state id, so it keeps no module state: listen-fire credential update {name} gives it one (a credential from the environment sets LF_SECRET__{NAME}__LF_STATE_ID)` |
| the project's store keeps no module state (see below) | `this command keeps no module state` |
| the handle is used after its call | `this call has ended` |
| a call writes too often | `this call made 1000 writes to module state, the most one call may` |
| a key is empty or too long | `a module state key is 1 to 512 bytes; this one is {n}` |
| a value is too long | `the value of "{key}" is {n} bytes; a module state value may be at most 262144 bytes` |
| a value is not JSON | `the value of "{key}" is not JSON` |
| a value nests too deep | `the value of "{key}" is nested more than 128 levels deep; a module state value may nest at most 128` |
| one state would be too large | `this credential's state for {module} would hold {keys} keys and {bytes} bytes; one state may hold 10000 keys and 16777216 bytes` |
| one module's share would be too large | `{module} would hold {bytes} bytes of this tenant's module state; one module may hold 67108864` |
| the tenant's total would be too large | `this tenant's module state would hold {bytes} bytes; it may hold 268435456` |

A project whose store cannot keep module state still runs. A store module is one such store, and a Postgres database that has not been set up with the current `@lf/postgres-store` is another. `listen-fire` prints one line to say why, such as `the store module "{name}" keeps no module state`, or that the database's `lf` schema has no module state tables and `listen-fire connect @lf/postgres-store` creates them. A module that asks for state is refused with the text in the table.

## Limits

| Limit | Value |
|---|---|
| A key | 1 to 512 bytes |
| A value | at most 262,144 bytes (256 KiB), valid JSON, nested at most 128 levels |
| One state (one credential, one module) | 10,000 keys and 16,777,216 bytes (keys plus values) |
| Writes in one call (`set`, `delete` and `compare-and-set`, counted whether or not they wrote) | 1,000 |
| One module's share of a tenant | about 67,108,864 bytes (64 MiB) |
| A tenant's total | about 268,435,456 bytes (256 MiB) |

The two totals are "about" because `listen-fire` does not lock the whole tenant while it writes: when several states are written at the same moment, each may pass the total by at most one value. One state's own limits are exact.

## The state id

State is kept under the credential's state id and the module's package, such as `@lf/google-drive`. The id, not the credential's name, finds the state, so renaming a credential keeps it.

- **`credential add` makes the id.** It is a random lower case uuid, written into the entry as the field `lf_state_id`.
- **Editing a credential's own fields keeps the id.** `credential update` of a static field changes nothing about the state.
- **A new OAuth sign-in makes a new id and deletes the old id's state.** A new sign-in can be a different account, and one account's state is no use to another. `credential update` of an entry that has no id gives it one; it deletes nothing.
- **An entry with no id is refused by name**, with the text above, when a module asks for state.
- **A credential from the environment** carries the id as one more variable: `LF_SECRET__<NAME>__LF_STATE_ID`.
- **A module may not declare a credential field of that name.** `listen-fire` keeps it for itself, and a module's own answer to a credential update cannot change it.
- **Two entries that hold one id share the state.** This happens when an entry is copied by hand. Deleting one of them keeps the state, and deleting the last one deletes it.
- **Another project that uses the same secrets file has its own state database.** Deleting a credential in one project does not delete its state in the other.

## Where it is kept

State lives in the project's database, in two tables, the same in both databases.

| | SQLite | Postgres |
|---|---|---|
| Where | `.lf/state.db` | schema `lf`, set up by migration 20 |
| Keys and values | `module_state` | `lf.module_state` |
| Counts for each state | `module_state_usage` | `lf.module_state_usage` |

- `module_state` has one row for each key. `module_state_usage` has one row for each state, with its key count and its bytes, and the limits are checked against it.
- A write is one transaction. Two writers of one state take turns.
- Postgres rows carry the tenant the store was opened for, and the tenant totals count only that tenant's rows. A SQLite file has one tenant.
- Values are stored exactly as given. They are not encrypted, so anyone who can read the database can read them, and a copy of the database carries them.

## For the operator

```
listen-fire modules state list [<credential or state id>] [--json]
listen-fire modules state delete <state id>
```

With no argument, `list` shows one line for each state: its id, the module, the credentials that reach it, and its size.

```
$ listen-fire modules state list
9b1f0c2e-3d4a-4e0b-8c1f-5a6b7c8d9e0f  @lf/keeper  k1  1 keys, 12 bytes
```

- A state no credential reaches shows `no credential reaches it` where the names go.
- Nothing kept shows `no module state is kept here`.
- With `--json`, `{"states":[{"stateId":…,"module":…,"credential":…,"keys":…,"bytes":…}]}`. `credential` is null when none reaches it.

With a credential's name or a state id, `list` shows every key and value: `<module>  <key>  <value>`, one line each, or `{"entries":[{"module":…,"key":…,"value":…}]}` with `--json`. An operator can read every value this way.

```
$ listen-fire modules state list k1
@lf/keeper  reads  1
```

`list` never creates the database or its tables. A name that is neither a credential nor a state id is refused: `no credential is named {which}, and no module state has that id`. A credential with no id is refused: `credential "{which}" has no state id, so it keeps no module state`.

`delete` removes one state by its id and says how many keys it held:

```
$ listen-fire modules state delete 9b1f0c2e-3d4a-4e0b-8c1f-5a6b7c8d9e0f
deleted the module state 9b1f0c2e-3d4a-4e0b-8c1f-5a6b7c8d9e0f (1 keys)
```

An id no state has is refused: `no module state has the id {id}`. `listen-fire credential delete` deletes the state its credential reached, unless another entry holds the same id. When it cannot, it says which state is left and the `delete` command to run.

## Where a host does not lend it yet

- **The module kit's own Node loader, and `serve-module`, cannot run a module that keeps state.** A module that declares `"state"` runs in `listen-fire`. Run in Node, it does not run. An embedder that loads components in Node cannot load one until a later release lends the handle.
- **A served module (a process started by `serve-module`) keeps its `ctx.kv` as before,** in files, and is not this page's subject.

## Changes

- **The release that ships module state:** first version. An addition: a module that declares nothing, and a credential entry written before it, behave as they did. `credential add` now writes one more field, `lf_state_id`, into the entry.
