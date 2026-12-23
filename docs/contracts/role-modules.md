# A module that fills a role

You run ten workers that call the same vendor, and you want one count of calls for all of them. A module installed from the registry can fill the limiter role and keep that count in your Postgres. This page says what such a module declares, how listen-fire checks it, how it is started and kept, what it is sent, which refusals you can meet and what each one means.

This page carries no version number of its own. It describes `listen-fire` from the release that ships it. [The module lock](module-lock.md) says how a module is stored and named, and [the lent connection](lent-connection.md) says what a module that declares `connect` is given.

- **Who reads this:** the author of a module that fills a role, and an operator who installs one.
- **This release runs five roles: the limiter, the models role, the judge, ocr (reading text from a scan) and files (keeping files).** A module that fills any other role can be added and stored, and listen-fire refuses to run it.
- **A module that fills a role is written `role=@scope/name`**, such as `limiter=@lf/postgres`. Under `core:` in `lf.yaml` the key is the role and the value is the plain name: `core: { limiter: "@lf/postgres" }`.

## What a module declares

```json
{
  "name": "@lf/postgres-limiter-module",
  "version": "0.1.0",
  "lf": {
    "name": "@lf/postgres",
    "role": "limiter",
    "component": "dist/limiter-postgres.wasm",
    "capabilities": ["connect"]
  }
}
```

- **`lf.role`** is the role the module fills. `lf.name` stays the plain name, `@lf/postgres`.
- **The file exports one interface, `lf:module/<role>@0.1.0`**, here `lf:module/limiter@0.1.0`, with one function:

  ```wit
  interface limiter {
    handle: async func(envelope: string) -> string;
  }
  ```

  listen-fire compares the export with each role's interface as a whole. `lf:module/limiter@0.2.0` is not the limiter's contract.
- **The world a Rust limiter builds against** is `limiter-component` in `packages/module-kit/wit/module.wit`:

  ```wit
  world limiter-component {
    import host;
    import net;
    import wasi:clocks/monotonic-clock@0.3.0;
    export limiter;
  }
  ```

- **`lf.capabilities`** lists what the module is lent: `connect`, and `state` for an adapter. A role module may declare `connect`, and an adapter, a plugin or a module that fills the judge role may declare `models` (below). A module that fills a role is lent no state in this release.
- **A module offers one contract.** A file that exports the limiter's interface and the adapter's is refused.

## The three checks

Each check says what is wrong and which code names it. The command that meets it prints the text, then the code in brackets.

1. **The file offers the contract its manifest names.** The role in `lf.role` and the interface the file exports must be one pair.
   - `{written} says it fills the {role} role, but its file offers the {other} role's contract ({export}).`
   - `{written} says it fills the {role} role, but its file offers no role's contract: it does not export {expected}.`
   - `{written} says it fills the {role} role, but its file offers the adapter contract ({export}). A module that fills a role offers that role's contract instead.`
   - `{name} says it is an adapter or a plugin, but its file offers the {role} role's contract ({export}). Its package's lf.role says which role a module fills.`
   - `{written}'s file offers more than one contract ({exports, comma separated}); a module offers one.`
   - All five are `MODULE_CONTRACT_MISMATCH`.
2. **The capabilities the package declares are the ones the file imports.** `module "{name}" declares capabilities [{declared}] in its package, but its component imports [{imported}]: rebuild it with the module kit, or correct lf.capabilities` (`MODULE_CAPABILITIES_MISMATCH`). A name that listen-fire does not lend is refused: `lf.capabilities names "{name}", which this listen-fire does not lend (it lends: state, connect, models)`.
3. **`connect` is declared only by a module that fills a role, and `models` only by an adapter, a plugin or a module that fills the judge role.** `{written} declares the capability connect, which listen-fire lends only to a module that fills a role.` A module that fills the models role and declares `models`: `{written} declares the capability models, which listen-fire does not lend to a module that fills the models role: it would ask itself.` A module that fills any other role and declares `models`: `{written} declares the capability models, which listen-fire lends to an adapter, a plugin or a module that fills the judge role.` All three are `MODULE_CAPABILITY_NOT_LENT`.

Where each runs:

| Check | `add` | `modules publish` | `check` | when listen-fire loads the module to run it |
|---|---|---|---|---|
| 1, the contract | yes | yes | yes, for every module in `lf.lock` | yes |
| 2, the capabilities | yes | yes | for the module `core:` names | yes |
| 3, `connect` for a role | yes | yes | for the module `core:` names | yes |

- An adapter or plugin component whose lock declares `models` is lent `lf:module/host-models@0.1.0`; the cost of each answer rides the module's own answer, and is charged to a run only while a step of that run is calling the module (an adapter call or a plugin call). An ask made at any other time (a listen's poll, a webhook's set up or tear down, a plugin's answer to the host, a probe made by `check`) is answered, and its cost is charged to no run and recorded nowhere. While a step of a run calls it, each ask is held to that run's budget as a judge's is, and a refusal parks the run at its cap. One that asks without declaring it is refused when it asks: `<module> asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)`.
- A file that does not read as a WebAssembly component is placed by `add` as it is. Loading it refuses it, and compares again.
- `add` writes nothing when a check refuses the module.

## The envelope

One request goes in as a JSON text and one answer comes out, as [the limiter slot](limiter-slot.md) says. The envelope is adapter protocol 2's: the method in the body, `protocolVersion` as the text `"2"`, and the install's settings in `settings` on every request ([the envelope](store-slot.md#the-envelope)).

- The module answers `manifest` with `{ protocolVersion: 2, name, kind: "core", slot, methods, settings }`. `protocolVersion` is the number `2` there and the text `"2"` in a request.
- listen-fire checks the answer against the lock: `{written}'s manifest names the slot {x}, not {role}`, and `{written}'s manifest names the module {x}, not {name}`.
- `limiter.open` is sent once per process, before the first other method. A fresh instance after a trap is not sent it again: a role module opens from the settings each request carries.
- The `manifest` is answered without waiting on anything, so a session can read it while a call is in flight.

## The settings it declares

```json
"settings": [
  { "name": "url", "label": "the Postgres URL", "secret": true, "address": { "defaultPort": 5432 } },
  { "name": "schema", "label": "the schema holding the limiter's tables", "optional": true }
]
```

- **`address`** marks a setting whose value is a URL the module may connect to. `defaultPort` is the port of a URL that names none ([which addresses](lent-connection.md#which-addresses)).
- **`lf_tls_roots`** is an install field that listen-fire keeps for itself, not a setting the module declares ([TLS](lent-connection.md#tls)). It is optional, so `listen-fire connect` does not ask about it; `--setting lf_tls_roots=<path>` gives it.
- **The secrets entry** for `limiter=@lf/postgres` is `limiter_postgres`, and its `module:` is `limiter=@lf/postgres`. In the environment each field is `LF_SECRET__LIMITER_POSTGRES__<FIELD>`, and the entry's module is `LF_SECRET__LIMITER_POSTGRES__MODULE=limiter=@lf/postgres`.
- **Several entries naming one module.** When more than one secrets entry says its module is `limiter=@lf/postgres`, listen-fire reads one and `check` warns about each of the others (`SECRETS_ENTRY_UNREAD`): `the secrets entries "models_anthropic" and "spare" both name models=@lf/anthropic: listen-fire reads "models_anthropic" and not "spare"; remove the one you do not mean`. An entry that holds a credential for the module is not counted.
- `listen-fire connect limiter=@lf/postgres` asks the module's settings that are not optional, writes the entry and opens the module once. A setting the module declares optional is left as the entry holds it (not set, on a first connect) unless `--setting` gives it. An optional setting that is `secret` is asked at a terminal, with hidden input; under `--yes` or with no terminal it is left the same way. It fetches nothing: a module that is not added answers `limiter=@lf/postgres is not installed here: listen-fire add limiter=@lf/postgres`.
- A value that is not an address, or a `lf_tls_roots` that cannot be read, is refused by `connect` and by `check` (`ADDRESS_SETTING_INVALID`, `TLS_ROOTS_INVALID`).
- **Running `connect` again keeps every setting it is not given.** Each question is asked with the value the entry holds now: enter keeps it, and so does `--yes`. Example: `listen-fire connect limiter=@lf/postgres --yes --setting url=…` keeps the `schema` given before, and the module still counts in that schema. To clear one, give it empty: `listen-fire connect limiter=@lf/postgres --yes --setting schema=` writes the entry without `schema`, so the module counts in `lf_postgres_limiter` again. This holds for every setting of every role module, and for `lf_tls_roots`.

## Which roles run

| Role | Interface | Time limit of a call |
|---|---|---|
| `limiter` | `lf:module/limiter@0.1.0` | 30 seconds |
| `models` | `lf:module/models@0.1.0` | 600 seconds |
| `judge` | `lf:module/judge@0.1.0` | 610 seconds |
| `ocr` | `lf:module/ocr@0.1.0` | 600 seconds |
| `files` | `lf:module/files@0.1.0` | 120 seconds |

Any other role is refused as it is run: `{written} fills the {role} role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles.` (`MODULE_ROLE_NOT_SUPPORTED`). Under `core:` it reads `lf.yaml: core.wake: wake=@lf/x fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED)`. `modules publish` says `publish` where this says `run`.

## How it is loaded and kept

listen-fire compiles the module once, on a thread of its own, and keeps it for the life of the process.

- **A command that runs programs** (`run`, `resume`, `runs rerun`, `drain`, `serve`, and the contract bridge `--contract-limiter-slot`) compiles the module as it opens, and keeps it as the process's limiter. A file that does not compile or does not agree with its manifest fails the command at that point.
- **The contract bridges of the other roles** load an installed module as a run does: `--contract-models-slot` the models module, and `--contract-judge-slot` the judge, with the models role it asks and the door it asks through.
- **The instance starts at the first call.** `drain` and `serve --doors-only` read the module's manifest as they open, so they start it then. `run` and a plain `serve` start it at the first call that needs the limiter. A module that speaks another protocol fails the open of the commands that read it at once, by name.
- **`listen-fire connect limiter=@lf/postgres`** starts it, opens it once and drops it when the command ends.
- **It is unloaded** when the process replaces the limiter, and when the process ends. Unloading closes every connection it holds.
- **`listen-fire check` loads it and asks its manifest.** It opens no connection.
- **A trap or a spin** (an endless loop, stopped at the time limit) fails the call being served and any call sent to the instance while it ran. The call that waited on it fails with the module's error text, and the next call starts a fresh instance.
- **A call past 30 seconds** fails as timed out, and its instance takes no new call. The instance is stopped as soon as no other call on it is still running: at once, unless its manifest is being read. Code still running in it is interrupted then, and every connection the instance holds is closed ([when listen-fire closes a connection](lent-connection.md#when-listen-fire-closes-a-connection)). The next call starts a fresh instance. A Node host that loads the component does the same, with the call's own deadline: the fresh copy has none of the old copy's in memory state.
- **A limiter's calls and a judge's judgments are sent one at a time.** listen-fire sends every limiter call of a process through one thread, which waits for the answer before it sends the next. Apart from the manifest, which may be read beside a call, a loaded limiter or judge is served one call at a time. A loaded models module is not: its calls overlap on the one copy ([a models module](#a-models-module)).
  - One slow call holds up the other limiter calls of that process until it ends, because each acquire, release and throttle waits its turn. A caller on listen-fire's own thread awaits the answer, so `serve`'s doors and the process's other work go on. A release made when a call lets its permit go is handed to listen-fire's runtime to send, so the code letting it go does not wait for it. Before the process exits, it waits for every release still on its way, at most the limiter client's own limit (30 s for a limiter run as a process, 35 s for an installed one). A release not answered by then is named in one line, and its place lapses at its `holdMs`. Against a limiter that does not answer, a shutdown (the end of a command, or `serve` stopped by a signal) can therefore take as long as that limit. The places the limits door holds for calls still in flight are released first, by the same path. A call told to wait more than 5 s for a place says so in one line, with the limit and the length of the wait.
  - A statement of `limiter=@lf/postgres` ends at 10 seconds, and its wait for a row at 500 ms. The loaded copy ends any call at 30 seconds. listen-fire waits 35 seconds for the answer, so the copy's own end always comes first.
  - **At 30 seconds** the loaded copy answers that the call timed out. The instance is stopped as soon as no other call on it is still running, and the connections it holds are closed then. Nothing of the call runs on after that.
  - **A limiter that did not answer is left alone for 35 seconds.** After a call ends unanswered, every call in the next 35 seconds, those queued behind it included, is not sent and fails at once as a fault that may be tried again (`… did not answer within 35s a moment ago, so it was not asked`). Nothing extends that time, and the first call after it is sent. So a silent database costs a process its time limit once, not once for each queued call.
  - A release in that time is not sent. The permit's place lapses at its `holdMs`, and listen-fire logs the release it did not send.
  - A throttle in that time is not sent, so the vendor's hold is not recorded. listen-fire logs it, and the vendor's reply it came with is still returned.
  - **`serve` opens its doors before its session.** A project whose session calls no module as it opens serves at once with a silent limiter. A project whose session calls a module as it opens (a connection's describe) waits out that call's 30 seconds, and `serve` then stops, naming the limiter.
  - Another process has its own copy and its own connection, and is not held up.
  - A module that is sent a second call while it is serving one may refuse it. `limiter=@lf/postgres` answers at once, without waiting, with a `module_error` that may be tried again: `limiter=@lf/postgres serves one call at a time, and another call is in flight`. listen-fire does not send one: it waits past the copy's own time limit for each answer, and sends nothing in the 35 seconds after a call that went unanswered.

## What every loaded module is held to

These hold for an adapter loaded as a WebAssembly component too.

- **Memory.** One loaded copy may hold 1 GiB (1,073,741,824 bytes), and the limit is not a setting. A call whose copy asks for more fails, and the next call starts a fresh copy. The text differs by what the module is:
  - An adapter's call fails with `module "airtable" asked for more memory during "describe" than the 1073741824 bytes one copy of it may have; it starts afresh on the next call`.
  - A role module's call fails with `the module asked for more memory than the 1073741824 bytes one copy of it may have; the copy was dropped`, after the role, the module and the method, such as `the models module models=@lf/anthropic: models.call: `.
- **How much memory a project can make listen-fire hold.** Each loaded module has one current copy, and that copy may hold 1 GiB. A copy whose call passed its deadline stays beside the fresh one until its last call ends, and at most 2 such old copies stay for one module (next bullet). So one module may hold 3 GiB. A judge's replaced copy is stopped at once, so it does not stay. An answer a module hands to listen-fire is copied out of the module's memory, and the copy is not counted in the module's 1 GiB.
- **A call that passes its deadline.** The caller of that call is told it timed out: `the module did not answer within 600s`, after the role, the module and the method. The copy takes no new call, and the next call starts in a fresh copy. So anything the module kept in memory between calls is gone. What it kept through listen-fire's module state is not affected.
  - Calls already in flight on the old copy end by their own answer or their own deadline. listen-fire stops the old copy when its last call ends.
  - Until then the timed out call's code can still run and send a web request. A module state write from it is refused (`this call has ended`). Under the module test kit, which lends each call an id, its web requests are refused too.
  - Code that computes for a whole deadline without once pausing is interrupted, and the calls on its copy fail with it.
  - At most 2 such old copies of one module are left. When a third would be, the oldest is stopped at once, and its calls fail with `another call on this copy of the module ran past its 600s deadline, so the copy was stopped`.
  - The connections the copy holds close when the copy ends ([when listen-fire closes a connection](lent-connection.md#when-listen-fire-closes-a-connection)).
- **Log lines.** A module's log lines are written to the error output by one writer, after each call. listen-fire keeps at most 1,000 lines for each call and then one line says how many it dropped (`5 more lines were dropped: listen-fire keeps at most 1000 lines of a module's for each call`). A line over 16 KiB is cut after its first 16,384 bytes, and ends `[cut: the line was N bytes; listen-fire keeps the first 16384]`. When the writer is 4,096 lines behind, later lines are dropped, and one line says how many (`N module log lines were dropped: the error output was not read fast enough`).
- **A cost the module reports** that is negative, not a number, or a line of more than 1,000,000,000,000 microdollars (one million dollars) fails the call: `… models.call answered a malformed cost: a line of more than 1000000000000 microdollars, the most one cost line may be`.
- **Where a module may reach** is decided from the name written in its request, before the name is looked up. A declared name that resolves to an internal address is connected to. An adapter's base address override lends its host on any scheme and any port. A role module's lends one origin ([a models module](#a-models-module)).

## A role filled by a Node module

Some modules that fill a role run as a Node program, not as WebAssembly. The modules list holds one as an npm package in its entry's `node` block, and `listen-fire add ocr=@acme/doc` installs it with the person's own npm after the warning and the question of [A Node module](module-lock.md#a-node-module). Everything above about names, `core:` and `connect` is the same for it. What differs is what listen-fire holds it to.

- **The role comes from two places that must agree.** The lock names the role (`ocr=@acme/doc`), and the install entry the package ships names it as `slot`. A start refuses a module whose entry says another (`NODE_MODULE_ROLE_DIFFERS`).
- **Held, as for a WebAssembly module:** the answer's size, in every role except store and movements, whose answers are read whole (the same limit: a longer answer is `ROLE_ANSWER_TOO_LARGE`), and the settings sent with each call.
- **Held only in part:** the time. listen-fire stops waiting at the role's time limit above and fails the call, and the program goes on until it ends by itself.
- **Not limited:** the addresses it reaches, the files it reads and writes, the programs it starts, and its memory. The hosts in its list entry are what its author says it reaches.
- **Not lent:** kept state and file bodies.
- **A key.** A host made token is refused for a role module that runs as its own process (`jwtBearer` is refused when the manifest is read). A Node module that needs a key to sign with takes it as a setting and signs itself, and says so in the entry's `holdsKey` sentence, which the warning prints. `@listen-fire/document-ai`, `@listen-fire/models` and `@listen-fire/wake-cloud-tasks` do ([the key page](signing-in-with-a-key.md#which-modules-are-still-sent-a-key)).

## Refusals of listen-fire

| Code | Text |
|---|---|
| `MODULE_ROLE_NOT_SUPPORTED` | `{written} fills the {role} role. This release of listen-fire can {run or publish} an installed module that fills a role only in the limiter, models, judge, ocr and files roles.` For a role that does run, a command that does not take such a module yet says `{written} fills the limiter role. This command does not work with a module that fills a role yet.` |
| `MODULE_CONTRACT_MISMATCH` | the five texts of check 1 |
| `MODULE_CAPABILITIES_MISMATCH` | the text of check 2 |
| `MODULE_CAPABILITY_NOT_LENT` | the text of check 3 |
| `ADDRESS_SETTING_INVALID` | `{written}: the setting "{name}" gives the address it connects to, but its value is not a URL with a host (scheme://host[:port]/…). The value is not shown.` (and the text for a scheme that has a port of its own, in [the lent connection](lent-connection.md#which-addresses)) |
| `TLS_ROOTS_INVALID` | `{written}: lf_tls_roots names {path}, which {why}` |
| `LIMITER_NODE_RETIRED` | in `lf.yaml`: `{at}: core.limiter: postgres_limiter is the Postgres limiter that ran as a Node process before listen-fire 0.18. It is now an installed module: run listen-fire add limiter=@lf/postgres, then listen-fire connect limiter=@lf/postgres, and write core: { limiter: "@lf/postgres" }. (LIMITER_NODE_RETIRED)` |

Other refusals have no code:

- A module setting named `lf_tls_roots`, in any case: `module "{module}" declares a setting named lf_tls_roots, which listen-fire keeps for itself`.
- `credential add --module` of an installed role module: `{written} fills the {role} role and takes no user credential: listen-fire connect {written} sets it up`.
- A build with no WebAssembly support asked to run one: `{written} is an installed module, and this build of listen-fire has no WebAssembly support (install the full listen-fire)`.
- `modules test` of a role module by name says no module that fills a role comes with this listen-fire, and to give its folder. By folder it is tested ([a module that fills a role](adapter-protocol.md#a-module-that-fills-a-role)).

`LIMITER_NODE_RETIRED` is the one place a project's own module name is refused: a project that names `postgres_limiter` under `core.limiter` gets the two commands to run.

## What the commands print

- `listen-fire add limiter=@lf/postgres --yes` prints what it stored, then `It may open connections, only to addresses you give it in its settings.`, and ends with `next: listen-fire connect limiter=@lf/postgres`.
- `listen-fire connect limiter=@lf/postgres` ends with `limiter=@lf/postgres answered as a limiter`.
- `listen-fire modules show limiter=@lf/postgres` prints the lock's facts, `fills the limiter role`, `connects to: the addresses in its setting url`, `settings: …` and `set up: yes (limiter_postgres)`, or `set up: no: listen-fire connect limiter=@lf/postgres`. It never prints a setting's value. `--json` adds `role`, `connects`, `addressSettings` and `setUp`.
- `@listen-fire/embed`'s `loadInstalledModules` runs the installed module that its `roles` option names for the models, judge, files or ocr role ([in a Node host](#in-a-node-host)), as `listen-fire` runs the one `core:` names. An installed role module that no role names is not started; its file is still read and checked against `lf.lock` with every other module's, so one that fails the check refuses the whole load. It refuses a role other than these four: `roles.limiter: @listen-fire/embed runs installed modules of the models, judge, files and ocr roles; give the limiter part to createEmbeddedHost as an object of your own. (MODULE_ROLE_NOT_SUPPORTED)`.

## In a Node host

A Node program loads a WebAssembly module that fills the models, judge, files or ocr role with `loadRoleBytes` from `@listen-fire/module-kit/component_role_host`. It gets back a client of the role's slot. The limiter and wake roles are not loaded this way.

```ts
const models = await loadRoleBytes(bytes, { role: 'models', name: 'models=@lf/anthropic', shown: 'models-anthropic.wasm', reaches: ['api.anthropic.com'], settings: { api_key } });
const answer = await models.call('models.call', { label: 'summary', system, userMessage, model: 'claude-sonnet-5' });
```

- **The bytes are the ones the program checked** (against the lock entry). One instance is made for the same bytes, name, role and hosts, and every call of every client of it overlaps on that instance.
- **The export must be the role's.** A module that exports another role's interface is refused: `the WebAssembly module judge-echo.wasm exports lf:module/judge@0.1.0, not lf:module/models@0.1.0: it does not fill the models role`. A manifest that names another slot is refused too.
- **Each call is the envelope above.** `call(method, params)` sends it with the settings the program passed, and answers the result or throws the module's refusal (`SlotRefused`, with the module's code). `handle(text)` sends an envelope the program wrote itself and answers the module's text.
- **The settings are the program's to pass.** Nothing reads an install entry or a secrets entry.
- **Each call is handed its own id and base URL in its envelope**, as an adapter's call is. A module built with this kit reaches its vendor through the call's `ctx.fetch`. A request through the global `fetch` is refused, and so is a read of the base URL by import. A module built with an earlier kit does one or the other, so its call fails with the code `built_against_older_kit` (`SlotRefused` for `call`, an envelope for `handle`) and the words `module "x" was built against an older module-kit than this host runs (it sent a request through the global fetch): rebuild it against this module-kit`. The import traps the instance, which starts afresh on the next call. Rebuild it with this kit. It still runs in listen-fire.
- **Its requests may reach** the hosts in `reaches` and the origin of the program's `baseUrlOverride`, as an adapter component's do.
- **A call's time limit is its role's**, from the table in [which roles run](#which-roles-run): models and ocr 600 seconds, judge 610, files 120. `callDeadlineMs` overrides it. Past it the call fails with `module "models=@lf/anthropic" did not answer "models.call" within 600s`. That copy takes no new call: the next call runs on a fresh copy, which has none of the old copy's in memory state, and the old copy is stopped when its last call ends. An adapter's copy is treated the same way.
- **A judge that declares `models` is lent the models role** through `lf:module/host-models@0.1.0`, as in listen-fire. The program passes `models`, a function that answers each ask with no cost (`modelsOverRole(role).asked` from `@listen-fire/embed` is one): the host charges each ask to the run whose judgment asked it. Without it the judge is refused as it loads: `judge=@lf/model declares models, and this host was given no models (the models of loadRoleBytes)`. A module of another role that declares `models` is refused in listen-fire's words, such as `models=@acme/echo declares the capability models, which listen-fire does not lend to a module that fills the models role: it would ask itself.`. Any other capability is refused by name.
- **Installed role modules.** `loadInstalledModules` (`@listen-fire/embed`) loads the role module `roles` names for each role this way, and answers it ready for `createEmbeddedHost`, beside the adapters and plugins. `roles` names the module as `core:` does and gives it its settings, its `baseUrlOverride` and its `callDeadlineMs`: `loadInstalledModules('./lf-modules', { roles: { models: { module: '@lf/anthropic', settings: { api_key }, baseUrlOverride } } })`. An installed role module that no role names is not started. Its file is still read and checked against `lf.lock` with every other module's, so one that fails the check refuses the whole load. A named module that is not installed in that role is refused in listen-fire's words: `roles.models.module: "@lf/anthropic" is not installed as models=@lf/anthropic. To install it: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic (MODULE_NOT_INSTALLED)`. The models role is loaded first: the judge and every adapter or plugin that declares `models` are lent it. A judge that declares `models` with no models role named is refused in listen-fire's words: `the judge module judge=@lf/model asks a model, and nothing fills the models role: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" } (MODELS_ROLE_EMPTY)`.
- **What listen-fire holds a role module to and Node does not:** the bound on an answer's size, the memory of one copy, and a judge's calls sent one at a time.

## Writing one

[Writing a module](../writing-a-module.md#a-module-that-fills-a-role) says how: a models, judge, ocr or files module in TypeScript with the module kit, or a limiter as a Rust crate built against the `limiter-component` world to `wasm32-wasip2` by a `build.mjs` such as `role-modules/limiter-postgres/build.mjs`. The limiter's methods and the cases a limiter must pass are in [the limiter slot](limiter-slot.md).

## A models module

`models=@lf/anthropic`, `models=@lf/openai` and `models=@lf/gemini` fill the models role. lf.yaml names one under `core: { models: "@lf/anthropic" }`, and every model call of a run goes to it. listen-fire builds no models module in: with none named, a program that asks a model is refused by `check` and before any run, at the line that asks, naming the commands that fill the role (`MODELS_ROLE_EMPTY`). A program that asks no model runs without one.

- **Its web requests go only to the hosts it is lent.** Those are the hosts its manifest's `reaches` names, over HTTPS on the default port (or any host over HTTPS on the default port, when its manifest declares `reachesAnyHost`), and the origin of the install's `base_url_override` when one is set: its scheme, host and port (the scheme's default port when it writes none), on any path. `http://127.0.0.1:8080/v1` lends `127.0.0.1` on port 8080 over plain HTTP, and no other port or scheme of that host. A request anywhere else is refused before anything is sent. The call then fails with the module's text, which names the host: `the host did not let this module reach api.anthropic.com (the Anthropic API)`.
- **`listen-fire connect models=@lf/anthropic`** asks the settings the module declares (`api_key`), the install field `lf_tls_roots`, and `base_url_override`: the address the module reaches its vendor at in place of the vendor's own, for a proxy or a test fake. `--base-url http://127.0.0.1:8080` gives it, as it gives an adapter its address, and prints the line `models=@lf/anthropic may reach http://127.0.0.1:8080, ...`; `--setting base_url_override=http://127.0.0.1:8080` gives it too. Anything but an http(s) URL is refused. A module of the models, ocr or files role is asked `base_url_override`; one of another role (a judge, a limiter) has none, so `--base-url` is refused by name and nothing is written. `listen-fire modules show <role>=<name>` lists `lf_tls_roots` and `base_url_override` beside the module's own settings.
- **`listen-fire check`** loads the module and reads its manifest. It sends nothing to the vendor.
- **A setting the module needs and has no value for** is refused before any run, when the project asks a model. It does when a program has an `extract` or `extractOne`, when the judge declares `models`, or when a program uses a module that declares `models` (an `lf-external.yaml` with `capabilities: [models]`, or a component whose manifest lists it). `check` and the start of `run` say which, and the command that gives it: `the models role's module models=@lf/anthropic has no value for its setting api_key (Anthropic API key): run listen-fire connect models=@lf/anthropic (or set LF_SECRET__<ENTRY>__API_KEY on an entry whose module is models=@lf/anthropic) (ROLE_MODULE_NOT_READY)`. The environment's value counts as a value. A project with none of these is not refused for it. listen-fire cannot tell whether a module that declares `models` asks a model, so each one a program uses holds an added models module to being connected: connect the module or remove it, and the refusal names the command. Every other role's module is held to the same rule whatever the programs ask.
- **Calls overlap.** Calls from runs in flight at once go to the one loaded copy side by side (the scans and files roles run at most 8 at once on a copy, [the variables](run-limits.md)). The copy answers each when its vendor does, so a slow answer holds up no other call. A limiter's calls and a judge's judgments, by contrast, are sent one at a time (above).
- **A call ends at 600 seconds** inside the copy, and fails with `the models module models=@lf/anthropic: models.call: the module did not answer within 600s`. If the copy has not ended it by 605 seconds, listen-fire stops waiting, fails the call with `did not answer within 605s` and releases its place. What happens to the copy is the rule above for a call that passes its deadline.
- **Calls are counted under the limits the module declares**, as an adapter's calls are. The models modules declare 8 calls at once for each credential. A call is counted under the module's written form and the secrets entry its settings are kept under, so two entries of one module are counted apart. Its place is released when the call ends, and before the process exits when the call was dropped.
- **A models module removes plain copies of its key from a vendor's error text**, any run of 6 or more of the key's characters. A vendor, or whatever answers at an operator's base address override, that sends the key back in another form (encoded in base64, for example) is not caught, and that text reaches the run's record and the error output.
- **A models module is trusted with the key of every project that connects it.** One loaded copy answers every call from that project, so install one only from a publisher you trust with those keys.
- **A call that passes its time limit is ended by listen-fire, not by the module.** The module's web requests take no abort signal. listen-fire fails the call and stops the copy once its other calls have ended. The request goes on until then, so a retry of the call, which starts in a fresh copy, can run beside it.
- **A vendor that reports no token counts gives a call with usage zero and cost zero.** The answer is kept.
- **A vendor's "slow down"** is read by the module, which waits as the vendor asks (at least 1 second, at most 120) and tries the call again. listen-fire does not hold the module's limits for it.
- **The contract bridge `--contract-models-slot [--dir <project>]`** serves the project's models module the way a run reaches it, counted as a run counts it. The slot's conformance cases reach it there.

## A judge asks the models role

A module that fills the judge role and declares `models` in `lf.capabilities` imports `lf:module/host-models@0.1.0` (the module kit builds it so, and its `componentModels` gives it the `chat` and `chatStructured` a served module's `ctx.models` has). Its one function hands the host one request, the models door's `HostModelRequest` as JSON, and answers the door's `HostModelAnswer` as JSON, or the text of why not.

- **listen-fire makes each model call the judge asks for.** It sends the call to the project's models module and hands the answer back. The judge is given none of that module's key, settings or base address. The request is answered on the thread that awaits the judge (in `run`, `drain` and `serve`, listen-fire's one main thread; the judge runs on a thread of its own), by the same function that answers a served module's door.
- **What the judge is told of a failed call** is the models module's own text, which names no key and no base address. A 401 from Anthropic reaches the judge as `the models module models=@lf/anthropic: models.call: the Anthropic API answered 401 to the api_key setting: check that it is a current Anthropic API key …`, with nothing of the vendor's body; an address it cannot reach as `… could not connect to the Anthropic API`.
- **At most 8 asked calls are in flight at once in the process.** One judge copy may have at most 4 of them. An ask over the 8 waits for a place, and the judgment's deadline bounds that wait.
- **One judgment at a time.** The host sends a loaded judge one judgment at a time; a second waits for the first's answer. The judge may ask only while the host waits for its answer: an ask at any other time is not made, and is answered `listen-fire makes a judge's model calls only while it waits for that judge's answer; this one was asked after`.
  - **A judge that computes without pause holds up every other run's judgment.** Those judgments wait their turn until this judgment's deadline passes (615 seconds). Then listen-fire stops that copy, and the next judgment goes to a fresh one.
- **The run pays, through the host.** Each asked call is made for the run the judgment is for. The host writes that run's id on the request, whatever the judge wrote. It charges each call's cost to that run itself, once.
- **The run's budget is checked before each asked call.** When the run has spent its cap, the call is not made. The judge is answered `this run's cost budget is spent: the priced call was refused before it started`, and the run is parked at its cost cap. A judgment can pass the cap by the calls already in flight, at most 4, as a program's parallel model calls can.
- **The judge is not handed the cost of its calls.** The host's answer to an asked call carries the text, the data and the tokens, and no cost. A cost the judge reports on its own answer is its own extra cost, read as any cost is. A malformed one (not a list, a negative amount, or a line over 1,000,000,000,000 microdollars) declines the judgment.
- **The judgment waits for its calls.** The host answers the judgment only after every call it asked has ended, so a judge that answers while its calls are in flight is answered after them.
- **A judge may ask any model, and any number of tokens**, within the run's budget: a request that names no `maxTokens` gets the host's own ceiling.
- **Bounds.** A request is at most 4,194,304 bytes: `a model request is at most 4194304 bytes; this one is {n}`. One instance has at most 4 calls in flight: `this module has 4 model calls in flight already, the most one module may at once`. Each call is held to the models role's own limits: the limits its module declares, and its deadline.
- **A judgment has one deadline,** 615 seconds, counted from when the judgment gets its turn (the judge role's deadline and its margin). It covers the call to the judge and the wait for the model calls the judge asked. When it passes, or when the host stops waiting for the judge's own call (its deadline, or the run cancelled), the judgment ends as an unanswered one and the next judgment takes its turn. Calls the judge asked that have not started are not made. Calls in flight run to their end, and keep their place under the models role's limits until then.
- **A call that ends after its judgment** is charged to the run if the run is still open. Otherwise it leaves one line on the error output, with its model and its cost lines and nothing else: `listen-fire: warning: a model call an installed module asked for ("claude-sonnet-5") ended after listen-fire stopped waiting for the judgment that asked it; its cost reached no run: [{"microdollars":7000,"label":"model:claude-sonnet-5"}]`. A call whose asker is gone before it starts is not made. A call still running as listen-fire exits is not waited for, and leaves one line naming the judge and the run: `listen-fire: warning: a model call the judge module judge=@lf/model asked for the run 3f… was still running when listen-fire exited; its cost is on no run because listen-fire exited before it ended`.
- **The copy is replaced after an unanswered judgment.** Only the host decides a judgment went unanswered: whatever the judge answers, an error with any code included, is an answer, and the host waits for its calls, charges them and keeps the copy. The host stops using the loaded copy and sends the next judgment to a fresh copy of the same module. It does not read or compile the file again. If the old copy asks for a model call after that, the call is not made, no run is charged, and it takes none of the 8 places. The old copy is answered `listen-fire stopped waiting for this copy's judgment and replaced the copy, so it makes no model call this copy asks for`. The old copy is stopped as it is replaced: code still running in it is interrupted at once, so it never runs beside the fresh copy. The next judgment waits for the one before it to end, at that judgment's deadline at the latest, and no longer. A judgment that ends answered keeps its copy.
- **The run records the judge as declined** when its judgment ends unanswered: `judgeUnavailable` says the judge module did not answer within the time.
- **Deadlines.** An installed judge's own call ends at 610 seconds inside its copy. The host waits 605 seconds for the answer to one model call the judge asks (the models role's 600 and a 5 second margin), counted from when the call is sent.
- **What stops a chain.** Only a judge is lent the models role, and nothing lends a module the judge. A models module that declares `models` is refused, so it cannot ask itself, and a limiter is refused, because a model call waits on the limiter.
- **`judge=@lf/model`** is such a judge: when a fuzzy write finds several candidates, it asks one model which one is the record. A project runs it when it names it, `core: { judge: "@lf/model" }`; a project that names no judge has `@builtin/none`, which never decides. `check` loads it and asks nothing of the models role, and `listen-fire --contract-judge-slot` serves it to the judge slot's conformance cases.

## Changes

- **0.18.1**: `loadInstalledModules` runs the installed module its `roles` option names for the models, judge, files or ocr role, and loads no role module that no role names. A judge in a Node host is lent the models role. A Node program loads a module that fills the models, judge, files or ocr role (`loadRoleBytes`, [in a Node host](#in-a-node-host)). A role module's call is handed its id and base URL in its envelope, and the module reaches its vendor through the call's `ctx.fetch`.
- **Unreleased** (listen-fire 0.18): the page is new. A module whose manifest names the role `limiter` is run, kept for the life of the process and sent the limiter slot's methods as one text each. It may declare `connect` and is lent `lf:module/net@0.1.0` ([the lent connection](lent-connection.md)). A manifest's setting may declare `address`. The install field `lf_tls_roots` is added. New refusals: `MODULE_CAPABILITY_NOT_LENT`, `ADDRESS_SETTING_INVALID`, `TLS_ROOTS_INVALID`, `LIMITER_NODE_RETIRED`, `ROLE_MODULE_NOT_READY`, `MODELS_ROLE_EMPTY`. listen-fire builds no models module in, so nothing fills the models role unless lf.yaml names a module. The text of `MODULE_ROLE_NOT_SUPPORTED` and the texts of `MODULE_CONTRACT_MISMATCH` for a file that offers another role's contract changed. A module whose manifest names the role `models` is run too: its web requests are lent to its `reaches` and to the origin of its `base_url_override` (scheme, host and port), its calls overlap on one loaded copy and are counted under its declared limits, and `--contract-models-slot` serves it. A module that fills the judge role may declare `models` and ask the models role through `lf:module/host-models@0.1.0`; any other module that declares it is refused (`MODULE_CAPABILITY_NOT_LENT`). Before this release a module that fills a role could be added and stored, and nothing ran it.
