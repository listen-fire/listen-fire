# Embedding the engine

Your customers want your product to act for them when something happens in it: when a company is added, post it to their Slack; when a deal moves stage, follow up an hour later. With the engine embedded, each customer, or the customer's AI agent, writes that job as a short program, and you run it inside your own Node process. The engine is compiled to WebAssembly. It needs no server of ours, and it makes no network calls of its own.

You supply four things:

- your product as a module: the code a program reads and writes your data through;
- a place to keep each customer's keys;
- the AI models a program may call;
- the limits each run must keep.

[`examples/embed-saas`](../examples/embed-saas) is a small product built this way. A customer saves a program over HTTP, creates a company, and the program runs. Its tests give two customers different fields and their own Slack workspaces, and run everything end to end.

## Install

```sh
npm install @listen-fire/embed @listen-fire/engine @listen-fire/engine-contracts @listen-fire/module-kit
```

The packages run on Node 24.20 or later. The language, engine and embedded host packages and the embedding example are tested on 24 and 26; the module kit, the modules and the `listen-fire` tool are tested on 24. With TypeScript, set `moduleResolution` to `node16`, `nodenext` or `bundler`. Plain `node` works too, through the packages' `typesVersions`.

| package | what it is |
|---|---|
| `@listen-fire/embed` | `createEmbeddedHost`: connects modules, checks and saves programs, and runs them (section 2). |
| `@listen-fire/engine` | The engine. You import it through its public entries, `@listen-fire/engine/public/<entry>` (section 3). |
| `@listen-fire/engine-contracts` | The types the engine is handed: a run's input, the customer's id, an arrival, a waiting run's state, the module protocol. |
| `@listen-fire/module-kit` | `defineModule`, to write a module, and the code that loads one, in your process or as a process of its own. |
| `@listen-fire/movement-lang` | The language's parser and checker. The engine depends on it. |
| `@listen-fire/authoring-mcp` | The tools an AI agent uses to write, check, save and run a customer's programs, over MCP (section 7). Optional. |
| `@listen-fire/model-providers` | OpenAI, Gemini and Claude on Vertex, for a program's `extract(…)` calls. For Claude itself, see section 4. Optional. |
| `@listen-fire/file-text` | Reads the text of a PDF, a deck, a spreadsheet or an audio file. Without it, a program that extracts from a file fails, naming the file. Optional. |
| `@listen-fire/slack`, `@listen-fire/attio`, `@listen-fire/google-drive`, … | Ready-made modules. A program connects each by its `@lf/` name, such as `@lf/slack` (section 2). |

The engine, `engine-contracts` and `movement-lang` share one version number. Every other package has its own, and its peer dependencies say which engine versions it works with.

## 1. Your product as a module

A program reads and writes your product through a module. You write the module once, with `defineModule`:

```ts
import { defineModule } from '@listen-fire/module-kit';

export const crm = defineModule({
  kind: 'adapter',
  name: '@acme/crm',
  manifest: {
    adapterType: 'crm',                  // a program connects it as `#crm`
    displayName: 'CRM',
    supportedTriggers: ['webhook'],
    methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord', 'updateRecord'],
    declaredCredentials: ['crm'],
    introspectedSchema: true,
  },
  credentials: [{ name: 'crm', kind: 'static', fields: [{ name: 'api_key' }] }],
  create: (ctx) => crmAdapter(ctx),      // your methods, for the customer in ctx.config.tenant
});
```

`create` builds the module for one customer, and `ctx.config.tenant` says which one. So `describe` can answer with that customer's own fields. In the example, one customer's `Stage` is a choice of `Lead` or `Customer`, and another's is a choice of `Prospect` or `Partner`. When the first customer saves a program that writes `Stage: "Partner"`, the save is refused with `MOV_ENUM_UNKNOWN_VALUE`.

To let programs listen for new records of a type, mark it `listenable`, and say your product will report them with `delivery: 'connection'`:

```ts
listEntryPoints: async () => [{ typeId: 'Company', displayName: 'Company', readable: true, writable: true, listenable: true, delivery: 'connection' }],
```

You then report each new record to the host (section 2). [`examples/embed-saas/src/crm.ts`](../examples/embed-saas/src/crm.ts) is a whole module. [Writing a module](writing-a-module.md) builds, tests and publishes a smaller one.

## 2. The embedded host

`createEmbeddedHost` runs your customers' programs. You give it your modules. It checks each program when it is saved, runs the programs that listen for what you report, and keeps the runs that wait.

```ts
import { createEmbeddedHost } from '@listen-fire/embed';
import { pricedModels } from '@listen-fire/engine/public/embed';
import { slackModule } from '@listen-fire/slack';

const host = createEmbeddedHost({
  modules: [crm, { module: slackModule, package: '@lf/slack' }],
  engine: { llm: pricedModels({ extractCall: models }) },
  limits: { maxSteps: 100_000, costCapMicrodollars: 50_000 },
});

// A customer connects your CRM, and their own Slack.
await host.connect('acme', { name: 'workspace', module: crm, credential: { api_key } });
await host.connect('acme', { name: 'slack_workspace', module: slackModule, credential: { accessToken } });

// The customer saves a program.
await host.save('acme', { name: 'announce', source });   // { saved: true, listens: 1 }

// A company is created in your product. You report it.
await host.dispatch('acme', {
  adapterType: 'crm',
  arrivals: [{ edge: 'Company', identity: company.id, landing: { recordId: company.id, recordType: 'Company', fields: company } }],
});

// From a scheduler: continue the runs that are waiting.
await host.tick();
```

The customer's program, `source`:

```
app = connect #crm using workspace
team = connect `@lf/slack` using slack_workspace

listen to app-[c:Company]-> fire announce {
  general = only(team-[ch:Channels WHERE ch.Name == "general"]->)
  if (general == null) { fail("no #general channel") }
  write general-[:Messages]-> { Message: "New company: ${c.Name}" }
}
```

When you report the new company, `announce` runs and posts its name in the customer's #general channel.

### Naming the modules

You choose the name a program connects each module by.

- A module you list on its own is connected as `#` and its adapter type: `app = connect #crm using workspace`.
- A module you list with a package name, `{ module: slackModule, package: '@lf/slack' }`, is connected by that name: ``team = connect `@lf/slack` using slack_workspace``. `listen-fire` connects it the same way, so a program written for `listen-fire` runs here unchanged.

Use the same names in the handbook and guidance your customers' agents read.

### Modules from a registry

You want Airtable in your product. You want your customers to run the version you tested. `listen-fire add` writes that version into a file called `lf.lock`. `listen-fire install` then fetches the module `lf.lock` names.

Loading a module needs two more packages, `@bytecodealliance/jco-transpile` and `@bytecodealliance/preview3-shim`: `npm install @bytecodealliance/jco-transpile@0.25.0 @bytecodealliance/preview3-shim@0.15.0`.

Your build runs `listen-fire install --frozen`, which makes the `lf-modules/` folder from `lf.lock`. This Dockerfile assumes the image already has the `listen-fire` command and Node 24.20 or later (the embedded host is tested on 24 and 26). It also assumes the build can reach the registry:

```dockerfile
COPY lf.yaml lf.lock ./
RUN listen-fire install --frozen
COPY dist ./dist
CMD ["node", "dist/server.js"]
```

Your code loads that folder and connects the module. The websites the module may call come from its manifest, which `lf.lock` pins. You copy nothing by hand. Change `base` to your Airtable base. Change the token to your customer's:

```ts
import { createEmbeddedHost, loadInstalledModules } from '@listen-fire/embed';

const modules = await loadInstalledModules('./lf-modules');
const airtable = modules.find((m) => m.package === '@lf/airtable');
if (airtable === undefined) throw new Error('lf.lock does not name @lf/airtable');
const host = createEmbeddedHost({ modules, moduleHost: () => ({ constructionArgs: { base: 'Pipeline Tracker' } }) });
await host.connect('acme', { name: 'crm_key', module: airtable.module, credential: { access_token: 'replace-with-your-token' } });
```

A program then connects the module by its package name: ``crm = connect `@lf/airtable` using crm_key``.

A product that keeps the entries of `lf.lock` and the module files in its own storage checks one entry with `verifyLockEntry({ name, entry, bytes })`, where `entry` is the JSON text of `modules[name]` (`lockEntryText(lockText, name)` takes it from the text of `lf.lock`). It answers `{ ready }` or `{ refused }` as the folder path does, and `loadVerifiedModules` loads the ready ones. `verifyLockEntry` copies the bytes once, hashes the copy and loads the copy, so a buffer your product changes or reuses afterwards changes nothing that loads; `loadVerifiedModules` refuses a verdict that those two functions did not make. Each live verdict holds one copy of its module's bytes, so let a verdict go once its module is loaded or no longer wanted. Two mistakes throw a `TypeError` instead of answering a verdict: `bytes` that is not a `Uint8Array` or a `Buffer` (a `DataView` or a typed array of another kind is refused), and a verdict that no check made (the message names the element of the list and its module).

Loading checks every file against `lf.lock`. When a file has changed, loading fails and names the file. Run `listen-fire install` to fetch that file again. A WebAssembly module loads this way. A module the list publishes as a Node program starts as a process, below. The formats of `lf.lock` and the module files are in the lock contract, the document every reader of them follows ([module-lock.md](contracts/module-lock.md)).

### Node modules from a registry

A module the list publishes as a Node program runs as its own process. `listen-fire install` places it under `lf-modules/` and `loadInstalledModules` leaves it alone. `nodeModulesIn('./lf-modules')` names each one it left, and `startInstalledNodeModule` starts one:

```ts
import { createEmbeddedHost, loadInstalledModules, startInstalledNodeModule } from '@listen-fire/embed';

const loaded = await loadInstalledModules('./lf-modules');
const crm = await startInstalledNodeModule({ project: '.', name: '@acme/crm' });
const host = createEmbeddedHost({ modules: [...loaded, crm.module] });
await host.connect('acme', { name: 'north', module: crm.module.module, credential: { token: 'dev-token' } });
```

A program connects it by its name in `lf.lock`: ``crm = connect `@acme/crm` using north``. `await crm.stop()` ends the process.

- `startInstalledNodeModule({ project, name, hostUrl, callDeadlineMs, startTimeoutMs })` answers `{ module, stop() }`. `project` is the folder that holds `lf.lock` and `lf-modules/`. `name` is the module's key in `lf.lock`.
- Before it runs anything, it checks the module's folder against `lf.lock` and against what npm recorded when it placed the package, as `listen-fire` does. It refuses a failure by name, with a code such as `NODE_MODULE_NOT_INSTALLED_HERE` or `NODE_MODULE_NODE_MISSING`. It reads no install record of this machine: your call is the agreement.
- The process is started with `PORT=0`, `PATH`, `MODULE_TOKEN` (unless the module's install entry names an `auth` field), `LF_HOST_URL` when you gave `hostUrl`, a token of its own in `LF_HOST_TOKEN`, the entry's `env`, and `LF_EXIT_WITH_PARENT=1`. Nothing else of your product's environment reaches it. Its standard error goes to yours.
- `hostUrl` is where the module reaches the doors your product serves for it, such as the models door. A door reads the caller with `startedModuleOf(authorization)`, which answers the module's name and what it declares. The models door then asks `modelsRefusal(holder)`, which answers the words `listen-fire` uses for a module that does not declare `models`. It last asks `budgetRefusal(request)`, which answers the refusal for an ask whose run has nothing left to spend.
- A call has `callDeadlineMs` to be answered, 600000 ms by default. The process has `startTimeoutMs` to say where it listens, 30000 ms by default.
- A connection's settings are the `constructionArgs` your `moduleHost` answers for it. They reach the module on every call, and are checked when the connection is first used. A setting the module does not declare, a setting it needs that is not given, and a value that is not text are each refused by name.
- When the process ends on its own, the next call starts it again, with its checks made again and a new token. A module that ends at every start fails each call with how it ended.
- A module that declares files, a poll or periodic tasks is refused when it starts (`NODE_MODULE_NOT_SERVED`). A module that declares a webhook starts, and no inbound request reaches it yet. Its other calls work.
- A Node module that fills a role, and a Node plugin, are refused by name.
- A warning a module answers with a write reaches the run's trace.

### Connecting

`host.connect(tenant, { name, module, credential })` connects one module for one customer. `name` is what the customer's program writes after `using`. The host keeps the credential in its secrets, under an id only that customer's runs can use. It builds the module's calls for each connection, over the module's one loaded copy (below). Connecting again under the same name replaces the connection. `host.disconnect(tenant, name)` removes it.

Some modules read their server's address from the credential, such as an MCP server's `url`. The module's package names that field (`lf.addressField`), and the loaded module says it as `module.addressField`, so you can show your customer the address before you connect it. The host lends that address's scheme, host and port to the calls made with that connection's credential, and to no other connection's calls.

A customer's address is reached over https on port 443 only. Set `lendAnyAddress` to let customers give other addresses: `loadInstalledModules('./lf-modules', { lendAnyAddress: true })`, or `loadComponentModule(path, { addressField, lendAnyAddress: true })`. Without it, `connect` refuses any other address and names it, for example `module "mcp": the address in "url" is http://127.0.0.1:9001; this host lends a credential's address over https on port 443 only (the embedding program allows others with lendAnyAddress)`. An address with a user name or password in it is refused either way. listen-fire does not check whether an address is on a private network.

A module that keeps state (`lf.capabilities: ["state"]`) keeps it for each connection, in the store you give as `moduleState`. `connect` adds the field `lf_state_id` to the stored credential: connecting a static credential again over the same module keeps the values, and any other connect, or `disconnect`, deletes them. [module-state.md](contracts/module-state.md#the-node-host) has the rest, including what your vault must do.

The store does the counting. Its `write` checks a key's change against the limits and makes it in one step, so two processes that share the store cannot pass a state's limits between them. The kit ships two stores and a check for your own:

- `postgresModuleState({ connect: () => pool.connect() })` keeps state in Postgres, in tables it makes on its first call. Lend a pool's connections, never one inside a transaction you opened, and set a `statement_timeout` on the pool. It was tested on Postgres 16, without a pooler.
- `memoryModuleState()` keeps it in memory, for tests.
- `checkModuleStateStore({ open })` drives a store of your own through every rule and answers what it got wrong. Give each of its two opens its own connection, and read `notChecked` in its answer as well as `found`.

[The store](contracts/module-state.md#the-store) says what each call must answer, what each Postgres error becomes, and how many statements a call makes.

Every call to a module you load in your own process has a time limit of 300 seconds, which `callDeadlineMs` changes when you load it. A call to a module that runs as a process has 600 seconds, which its own `callDeadlineMs` changes (below). Node cannot interrupt a module that never waits: it holds the host while it computes, and after the limit its handle refuses what it starts and the call's answer is the time limit's. A module's one loaded copy serves every tenant and connection that uses it: the host hands each call only its own connection's state, but what a module keeps in its own memory, or does across two calls at once, is the module's; a module is trusted with every tenant that connects it, and the host does not check which call a module's request names; if you need more, load your own copy of the module per tenant.

### Files

A module that moves files (`lf.capabilities: ["files"]`, such as Slack uploading a file) keeps them in the store you give as `fileStore`. `createEmbeddedHost` refuses a module that declares `files` when it is given none: `@lf/slack declares files, and this host was given no file store (fileStore)`.

- A store has three functions, and each call names the customer whose file it is: `store`, `read` and `remove`. [module-files.md](contracts/module-files.md#a-node-host) has what each must do and when the kit calls `remove`.
- A store with no `remove` is refused when the instance of a module that moves files is made (its first catalog or connect), not when the host is made, and a host given no such module never checks it.
- `memoryFileStore()` keeps every file in memory until `remove` or the end of the process, for tests and trials.
- `fileLimits` changes any limit on a call's files, such as `{ fileBytes: 10_000_000 }`. Each one not given is the number `listen-fire` itself holds. A limit that is not a whole number above zero, or a name that is not a limit, refuses the host when it is made, by name.
- A file a vendor owns, such as a Slack attachment a program read, never reaches your store: the kit refuses a module's read of it before the store is asked, whatever the store could read. `listen-fire` fetches such a file and stores it in the run before a write; the embedded host does not, so a write that carries one fails and its error names the file.

### Plugins

A module that offers functions (a plugin module, such as `@lf/pdf`) is passed in `modules` as a module is. `loadInstalledModules` answers it as `{ plugin, package }`, beside the `{ module, package }` of an adapter module. A program imports it as it does in `listen-fire` (``import { `@lf/pdf` as pdf } from plugins``) and calls `pdf.render("text")` with no `connect`, and the catalog lists each function under its package (`@lf/pdf/render`) with the spec the module's manifest holds.

- A file a function makes goes to your `fileStore`, held to `fileLimits`, and the program receives the stored file. A function that answers a file when no store was given fails the run: `@lf/pdf answered a file, and this host was given no file store (fileStore)`.
- A function that costs money reports it, and the run's cost shows it under `plugin:<function>`.
- Plugin modules and `engine.llm.transforms` are two ways to fill one slot, so `createEmbeddedHost` refuses both: `createEmbeddedHost was given plugin modules (@lf/pdf) and engine.llm.transforms: pass one of them`.
- Two modules that offer the same function are refused when the host is made, by name. A module that declares a credential is refused too: `@x declares a credential, and this host runs plugin modules that declare none`.
- A plugin module has no kept state in this host: the state of a module belongs to a credential, and a plugin module that declares one is refused, so a plugin is handed none. The kit lends a plugin state as it lends an adapter's, and `listen-fire` does.
- `moduleHost` is asked for a plugin module with `connection` set to the package's name.

### Role modules

A module that fills the models, judge, files or ocr role (`models=@lf/anthropic`, `judge=@lf/model`, `files=@lf/s3`, `ocr=@lf/gemini`) is installed as any module is, and `loadInstalledModules` answers it beside the others, ready for `modules`. It fills the engine's part for its role, so a program written for `listen-fire` runs here unchanged. Name the module for each role as `lf.yaml`'s `core:` names it, with the settings `listen-fire connect` would store for it:

```ts
const modules = await loadInstalledModules('./lf-modules', {
  roles: {
    models: { module: '@lf/anthropic', settings: { api_key: process.env.ANTHROPIC_API_KEY ?? '' } },
    files: { module: '@lf/s3', settings: { bucket, region, access_key_id, secret_access_key } },
  },
});
const host = createEmbeddedHost({ modules });
```

- `roles` names one module for each role (`module`, written without its role, as the modules list and `core:` write it). It gives that module `settings`, `baseUrlOverride` (your own address for the vendor) and `callDeadlineMs`.
- An installed role module that `roles` does not name fills nothing and is not started, as `listen-fire` runs only the module `lf.yaml` names. Its file is still read and checked against `lf.lock` with every other module's, so one that fails the check refuses the whole load. So two installed modules in one role load the one named.
- A named module that is not installed in that role is refused in `listen-fire`'s words: `roles.files.module: "@lf/s3" is not installed as files=@lf/s3. To install it: listen-fire add files=@lf/s3, then listen-fire connect files=@lf/s3 (MODULE_NOT_INSTALLED)`. A name with its role written in is refused: `roles.models.module: write "@lf/anthropic": the key gives the role. (MODULE_NAME_INVALID)`. A role other than these four is refused (`MODULE_ROLE_NOT_SUPPORTED`). A role entry keyed with its module written in (`'models=@lf/anthropic'`), or with no `module`, is refused saying what a role entry is: `roles.models.module is required: a role entry names its module, as roles: { models: { module: "@lf/anthropic" } }. (MODULE_NAME_INVALID)`.
- No role is filled unless `roles` names its module. A run that asks a model with no models role fails in `listen-fire`'s words: `nothing fills the models role, so no model can be asked: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" } (MODELS_ROLE_EMPTY)`. `listen-fire` refuses such a program before it runs; this host refuses it at the call.
- The models role is lent to the judge and to every installed adapter and plugin module that declares `models`. A module you load in process is lent it through `createEmbeddedHost`'s `moduleHost`, as the models of a step's call: `models: (spend, call) => modelsAsking((request) => role.hostModels(request, { module: name }))(spend, call.budget)`, where `role` is the models element `loadInstalledModules` answered and `modelsAsking` is the module kit's. Each ask then carries what the step's call may still spend, and is held to the role's price checks. Giving `loadInstalledModules` its own `moduleHost.models` beside a named models role is refused: pass one of them. A judge that declares `models` with no models role named is refused (`MODELS_ROLE_EMPTY`).
- A role module and your own object for the same part are refused, by name: `createEmbeddedHost was given models=@lf/anthropic and engine.llm.extractCall: pass one of them` (the judge with `engine.llm.arbitrateEntities`, the files role with `fileStore`). Two modules of one role in `modules` are refused too. An OCR role is lent to a TypeScript module you run in process as `ctx.ocr`, unless `moduleHost` gives one. With neither, `ctx.ocr.emptyBecause` says `the ocr slot is empty: this host has no OCR to lend its modules`, and a read throws it. A WebAssembly module is not lent OCR: its `ctx.ocr.read` throws that OCR "is not available to a WebAssembly module yet", and its package may not list `ocr` in `lf.capabilities`.
- A call to a role module is metered and checked against the run's cost cap as `listen-fire` checks it: the price floor before a model call, and the refusal of an answer that spent tokens at no cost. What a failed call was billed is charged to the run once.
- One check differs: the price floor before an OCR read counts one page, since this host has no PDF reader. `listen-fire` counts the PDF's pages, so it refuses a read of a long PDF near the cap that this host lets start.
- To wire a role by hand, load its bytes with `loadRoleBytes` and pass `packagedRole(component)` in `modules`. `modelsOverRole`, `judgeOverRole`, `fileStoreOverRole`, `ocrOverRole` and `hostModelsOverRole` give the object for one role alone, for `engine.llm`, `fileStore` or `moduleHost.models`. All are exported by `@listen-fire/embed`. The extraction client `modelsOverRole` gives goes in `engine.llm` through the engine's meter: `pricedModels({ extractCall: modelsOverRole(role).extractCall }).extractCall` (`@listen-fire/engine/public/embed`); given raw, it does not type check.

### A credential that signs in with a private key

A module may declare a credential of kind `jwtBearer`: the host signs a short statement with the private key and exchanges it for a token, and the module is sent the token, never the key. [Signing in with a key](contracts/signing-in-with-a-key.md) has the whole page.

The embedded host has no `connect`, so your program is the one that approves the declaration. `host.tokenDeclarationOf(module)` answers the declaration and the three fields that pin it. Show the declaration, above all its token address and that address's host, to a person, or to whatever review your operator chose, and store the three fields on the credential only after a yes. Storing them without showing the declaration approves it unread.

```ts
const [declared] = host.tokenDeclarationOf(module); // 1. get the declaration
await showToPerson(declared.canonical); //            2. show it
if (await personSaysYes()) await store(declared.fields); // 3. store the pin on a yes
```

### Saving

`host.save(tenant, { name, source })` describes again the connected systems the program uses, then checks the program against their connections and fields. The host keeps the check's answer, and hands it to the program's runs and to every run that wakes, so they do not check again while nothing the check read has changed. A program that checks clean is kept, pinned to this release (`ENGINE_VERSION`), with a plan of each of its listens, which the host routes your reports by. The answer is `{ saved: true, listens }`, the number of listens it declares.

Otherwise nothing is kept, and the answer says why:

```ts
{ saved: false, problems: ["MOVENG_CHECK: the movement program failed checking:\n  MOV_TRAVERSE_UNKNOWN_EDGE (line 4): 'app' has no collection 'Invoice' — it has: Company"] }
```

`save` also refuses a listen that filters an earlier step of its path on a record your module's reports don't carry, such as the board in `listen to f-[b:Boards WHERE b.Name == "Ops"]->-[n:Notes]-> fire a`. Only `listen-fire` looks up those records itself.

### Reporting what happened

When something happens in your product that a program could listen for, report it with `host.dispatch(tenant, delivery)`. A delivery is what one of the customer's modules says arrived:

```ts
{ adapterType, connection?, id?, arrivals }
```

- `adapterType` names the module.
- `connection` names the customer's connection it came for. Without it, the delivery reaches the listens on every connection of that module.
- `id` is the provider's own id for the delivery, if it has one. A second delivery with the same id runs nothing.
- Each arrival is `{ edge, identity, version?, landing: { recordId?, recordType?, fields }, key?, parents?, about?, notFor?, takenApplied?, occurredAt? }`, or `{ edge, key, gone: true }` for a record that went away ([reporting arrivals](contracts/adapter-protocol.md#reporting-arrivals)). An arrival whose `notFor` names a listen (by `listenPipeline`, the name `listen-fire` gives it too) skips that listen.

Hand each delivery to `dispatch` once:

- **It keeps the delivery in one write to your store** before any run starts: the arrivals, a row for each run it will start, and the waits those runs need. So when a run fired by a note waits for a new comment on it, a comment later in the same delivery reaches it, and the note that started the run never does.
- **It runs every listen the arrival matches**: a listen in one of the customer's saved programs, on that module, ending on the edge the arrival landed on, for the record type the landing states, whose `WHERE` the arrival meets. The new record is the fired function's parameter. A landing that states no `recordType` runs no listen.
- **It continues the runs waiting for what arrived.**
- **It runs each arrival once per listen.** The run takes a receipt for the arrival (`arrivalReceiptKey`: the edge, the record, the identity and the version) in the write that starts it, so a provider's redelivery runs nothing.
- **It answers `{ runs, notJudged }`.** `runs` holds an outcome for each run it started or continued.

If a run doesn't start within the call, its row stays queued, and `tick` starts it once a minute has passed since the delivery. If the store write fails, `dispatch` throws, naming each run that did not start, and forgets the delivery's `id`, so the provider's retry is kept again.

An outcome is `{ runId, tenant, program, movement, outcome }`, where `movement` is the function the listen fired, and `outcome` is `{ ok: true, writes, spentMicrodollars, parked, returned?, returnedUnwritable? }` or `{ ok: false, error }`. `parked: true` means the run is waiting. `returned` and `returnedUnwritable` are the ones `runMovement` answers with (see "Run a program"), and only an outcome of `host.run(tenant, { program, readsReturned: true })` carries them. A run a listen fires never has them, nor does a run that is waiting, nor one that finishes later on a `tick`. What the host writes to its store of a run never holds them.

`notJudged` lists each arrival a listen couldn't decide on: its `WHERE` reads a field your module couldn't read, or a record the arrival doesn't carry, or the arrival states no record type. That listen ran nothing for it. Each entry is `{ program, movement, pipeline, arrival, edge, adapterType, identity, recordId?, landing, reason, deliveryId }`, the fact `listen-fire` reports as `Arrival Not Judged`. Alert on it, or report the arrival again once the cause is fixed.

A delivery the host can't route throws, says why, and keeps nothing. That happens for a delivery:

- from a module you didn't give the host;
- for a `connection` the customer doesn't have, or with no `connection`, from a module the customer hasn't connected;
- with an arrival that doesn't parse;
- with an arrival that has no `key`, on an edge that doesn't start at the module's root.

The host writes a line to `log`, once per delivery, for each thing that ran nothing:

- an arrival a listen couldn't decide on;
- an arrival that doesn't fit the record type its listen states (`listen to stripe-[:Requests]-><Payment> fire paid` runs only on an arrival whose fields fit `Payment`);
- a listen this host doesn't run as written that your store holds anyway, from an authoring tool's save or a store written by hand;
- a program it can't read: one saved before 0.13 without the plans of its listens, or pinned to a release this one refuses. The line says to save it again.

The customer's other programs run as usual.

The host doesn't stop loops. If a program writes the kind of record it listens for, and your product reports that record, the program runs again on it.

### Running a program by hand

`host.run(tenant, { program, text?, readsReturned? })` starts a saved program now, as `listen-fire run` does. It runs the program's listens on `manual-[:Invocations]->`, and the program reads `text` as `run.Text`. It answers `[]` when the program isn't saved or has no such listen. With `readsReturned: true`, each outcome it answers carries what its function returned (`returned`, or `returnedUnwritable` saying why it has none); the host keeps neither.

### Telling programs what happened to the host

Every tenant's programs can listen to `system`, the host's own events (a run failed, a wait lost its record, a release was applied), with no import and no connect: `listen to system-[e:Events WHERE e.Kind == "Run Failed"]-> fire report`. The host keeps no facts about your runs and has no timer, so nothing arrives until you hand it the events:

```ts
import { createEmbeddedHost, systemEvents, type SystemRecords } from '@listen-fire/embed';

const records: SystemRecords = { /* failedRuns, pausedRuns, strandedWaits, releases, unjudgedArrivals, webBaseUrl, read from your tables */ };
let cursor: unknown;

// On your own schedule, once a minute for example:
const answer = await systemEvents(records, { cursor, filter });
cursor = answer.cursor;
await host.dispatch(tenant, { adapterType: 'system', arrivals: answer.arrivals });
```

- Keep `cursor` between calls. The first call sets it and reports nothing, so going live never replays what happened before.
- `filter` is the WHERE of the listen the poll is for, so only the kinds it names are read. Leave it out to read every kind.
- A host that never calls `systemEvents` still saves programs that listen to `system`. No event arrives for them.
- A module you register under the adapter type `system` takes the place of the unit.

The events and their fields are in [system events](contracts/system-events.md).

### Continuing waiting runs

A run that waits is kept in your store. A run that sleeps (`await sleep(1h)`) continues on the first `tick` after the hour. A run that waits for a reply (`await new msg-[:Replies]->`) continues when you report the reply.

Call `host.tick(now?)` from a scheduler. It:

- starts each run a delivery queued that its `dispatch` didn't start;
- continues each run whose timer is due by `now`, and each run an arrival woke;
- first forgets the logged arrivals that no waiting run reads and no running step could still read, and the identities whose module's re-send window has passed, so the log doesn't grow without end.

If several processes share one store, call `tick` only in the process that calls `dispatch`. A `tick` in another process could forget an arrival that a run in this one was about to wait for.

### Listing and cancelling runs

A run keeps the text it started on. When a customer saves a program again, its waiting runs carry on with the old text. `save` leaves them alone. To stop them, list them and cancel each one:

```ts
await host.save(tenant, { name: 'follow-up', source: newSource });
for (const run of await host.unfinishedRuns(tenant, 'follow-up')) {
  if (run.sourceHash !== sourceHashOf(newSource)) await host.cancel(tenant, run.runId);
}
```

`sourceHashOf` is yours: `sha256:` and the hex of the text's UTF-8 bytes.

`host.unfinishedRuns(tenant, program)` lists the program's runs that are waiting or in a step now. It reads your store only. Each entry has:

- `runId`, `program` and `movement`, the function the listen fired;
- `state`: `waiting` or `running`;
- `languageVersion`, the release the run is pinned to, and `sourceHash`, the hash of the text it runs;
- `startedAt`, when it fired;
- `waitsFor`: each place it waits, with its `reason` (`timer` with its `wakeAt`, `await` for a record to arrive, or `limit` for the cost cap).

`host.cancel(tenant, runId)` answers what it did:

- `cancelled`: the run was waiting. It now ends failed with `Cancelled by an operator`, as `listen-fire cancel` leaves a run. No `tick`, report or reply wakes it again. Its text is never read, so you can cancel a run pinned to any release.
- `cancelRequested`: the run was in a step. It stops at the engine's next ask of the host, which comes before its next read or write (not before the first request of a statement just asked) and within `limits.cancelCheckEvery` statements, and ends the same way. A write that is the first request of a statement may therefore still go out after a cancel that landed while the statement computed. A step in another process that shares your store can take up to `limits.cancelReadEverySeconds` longer to notice (default three seconds).
- `alreadyFinished` or `noSuchRun`: nothing was done.

A run that the cancelled run started with `fire` is a run of its own, and keeps going.

### The catalog

A customer's programs are checked and run against their catalog: the record types and fields of the modules they connected. The host builds it by asking each connected module for its record types and describing each one. When a customer's fields change some other way, such as a field added in your product, call `host.schemaChanged(tenant)`. `host.catalog(tenant)` returns it.

A system's description goes out of date when someone changes the system, so the host describes it again once its description is older than the limit for what asks:

| who asks | how old a description may be | limit to change it |
|---|---|---|
| a run, as it starts: `catalog(tenant, { purpose: 'run' })` | one hour | `limits.describedForRunSeconds` |
| an editor checking or offering fields while the author types: `catalog(tenant, { purpose: 'editing' })` | five minutes | `limits.describedForEditingSeconds` |
| an editor loading, and every save: `catalog(tenant, { purpose: 'now' })` | fetched then | `limits.describedJustNowSeconds` (five seconds), so a burst of saves asks the system once |
| `catalog(tenant)`, with no purpose | any age | none: only a system not described since it was connected or since `schemaChanged` is described |

An editor you build gets the customer's systems fresh on load, up to five minutes old while editing, and fresh on save. A change made in a system is seen by the next save. If a system cannot be described (its service is down), the host goes on with the description it has. Runs and editing do not ask that system again for a minute (`limits.describedAfterFailureSeconds`); a save or an editor loading asks again once five seconds have passed. Runs that start together share one describe of a system.

A run describes again only the systems its program uses, and a delivery only those of the programs that listen for it. A customer with ten connected systems whose program reads one has that one described, once an hour at most. The host learns which systems a program uses from the check it keeps for the program; for a text it has not checked, a save and `recheck` check it first on the descriptions the host holds, and describe again only the systems that check read. Another system described again, even with new fields, does not make that program's runs check again.

To tell a customer that a saved program no longer fits their systems before it next runs, call `host.recheck(tenant, { name })` in the background: after you are told a system's schema changed, or on a timer of your own. It describes again the systems the program uses, whatever their age, checks the program, and keeps the new check for its runs. It answers `{ checks, diagnostics }`, every diagnostic of the check, or null for a program the customer has not saved. When `checks` is false, the program's next run is refused before it starts. It starts no run and changes no saved text.

A run that waits is woken against the catalog it started with.

### Options

| option | default | what it is |
|---|---|---|
| `modules` | required | Every module a customer may connect. |
| `store` | in memory (`memoryEmbeddedHostStore`) | Where connections, saved programs, runs and waiting runs are kept. Over your database, each part is a table. The part for waiting runs (`runHost`) must pass the contract suite in `public/testing` (section 4). |
| `secrets` | in memory | Your vault: a `SecretsBackend` (`public/secrets`) with a `put` to store a new credential (section 4). |
| `engine` | none | AI models (`llm`), files, write locks (`locks`) and a trace (section 4). |
| `limits` | the engine's defaults | Each run's limits and cost cap (section 5). |
| `engineBuild` | `'speed'` | `'small'` runs the process on the smaller engine file (below). |
| `now` | the wall clock | The clock runs read, and that timers fall due by. |
| `moduleState` | in memory | Where modules that keep state keep it: a store (`get`, `entries`, `write`, `deleteState`, `deleteModule`, each naming the customer) that checks the limits in each write (section 2, Connecting). |
| `moduleHost` | a log of warnings and errors, no files | What a loaded module gets besides its customer and credential. |
| `log` | the console's warnings | Where the host says what ran nothing. |

The engine's own log lines go to stderr, never stdout. `routeEngineLogsTo` (`public/log`) sends them to your logger instead.

### The engine file

The engine ships as two WebAssembly files of the same engine in `@listen-fire/movement-lang`. The default, `movement.wasm`, is built for speed. `movement.small.wasm` is built for size: 2.1 MB gzipped against 3.4 MB, and a program takes about 1.4 times as long to run (131 lines: 19.3 ms against 14.4 ms; a call of a function handed to `map`: 5.0 microseconds against 3.0, on the package's benchmark). Both give the same results and the same trace. To run the smaller one, name it when you create the host:

```ts
const host = createEmbeddedHost({ modules, engineBuild: 'small' });
```

The choice belongs to the process: the engine loads once, so every host in it runs the build named last. Outside Node, pass the bytes or the URL of `movement.small.wasm` to `initEngine` from `@listen-fire/movement-lang`.

`examples/embed-saas/src/embedding.ts` is this and nothing more: a customer connects its CRM and, if it wants, Slack, and the HTTP routes call `save`, `dispatch` and `tick`.

## 3. Building your own host

If `createEmbeddedHost` doesn't fit your product, build your host from the parts it is built from. They come from the public entries of `@listen-fire/engine`:

| entry | what you use from it |
|---|---|
| `public/embed` | `inProcessHost`, `introspectAdapter`, `pricedModels`, `MovementEngineError` |
| `public/catalog` | `buildCatalogSnapshot`: the catalog a customer's programs are checked and run against |
| `public/movement-engine` | `runMovement`, `resumeMovement`, `checkPinnedInRust`, `checkAnswerInRust`, `functionWalksOf`, `parsePinned` |
| `public/inbound` | `listenPlansOf`, `plannedListensOf`, `listenFires`, `listenPipeline`, `arrivalReceiptKey`, `triggerAwaitsOf`, `landingTypesOf`, `landingNode`, `landingMisfits`, `arrivalTriggerOf`: from what arrived to a run |
| `public/secrets` | the secrets interfaces, and an in-memory vault to start from |
| `public/adapter` | the module interface, `Adapter` |
| `public/models` | the model list, a run's spend and its cost cap |
| `public/run-host` | the store and rules for runs that wait (`await`, `sleep`) |
| `public/log` | `routeEngineLogsTo` |
| `public/testing` | the contract suite your own store must pass |

**Load a module** with `adapterInProcess(module, context)` from the module kit. Use `secretsCredential` for its credential and `memoryKv` for its state. For an OAuth 2 credential, pass `secretsCredential` an `oauth2: { declaration, client }`, where `client` is your own app at the provider.

**Build a catalog** with `introspectAdapter(adapter, manifest)` for each connection, then `buildCatalogSnapshot`, with each schema under its connection's name.

**Check a program** with `checkAnswerInRust({ source, catalog, languageVersion: ENGINE_VERSION })`.

- When the program has no errors, it returns the check's answer, with any warnings among its diagnostics.
- Otherwise it throws `MovementEngineError`. For a check with an error, the code is `MOVENG_CHECK`, with each error diagnostic and its span in `details`. For a source that doesn't parse, the code is `MOVENG_PARSE`, with where in `details` (`{ loc }`). For a version this release doesn't run, it is `MOVENG_LANGUAGE_VERSION`.
- `listenPlansOf(answer)` reads the plan of each listen, to keep with the program.
- `functionWalksOf(answer)` reads each path a function follows from a connection, step by step: its edge, the record types it leaves and lands on, its alias and its `WHERE`.
- The engine hands a step's `WHERE` to your module only when `isPurePredicate` (`@listen-fire/movement-lang`) holds for it. So you can refuse, at save, a lookup your module can't answer.

**Decide whether an arrival runs a listen.** `plannedListensOf({ file, program, plans })` names each listen (`listenPipeline`) and reads which credential its connection uses. Then `listenFires(listen, arrival, { adapterType, credentialName, scoped? }, nowMs, answers?)` answers:

- `null`: the arrival is not this listen's to judge.
- `{ fires: true }`: run the listen.
- `{ skips, reason? }`: don't. `reason` says why when the arrival is of another record type.
- `{ undecided, unreachable? }`: it can't tell.
- `{ asks: [{ plugin, args }] }`: the listen's `WHERE` calls a function of your host. Ask each plugin, then call `listenFires` again with `answers`: each question with its `value`, or with `unreachable` and why.

`explainArrival` names the part of a `WHERE` that skipped an arrival. `arrivalTriggerOf` turns an arrival into the run's event: its landing, the records it carries, and `about`, stamped with its `occurredAt`.

**Filter earlier steps yourself.** In `listen to f-[b:Boards WHERE b.Name == "Ops"]->-[n:Notes]-> fire a`, the `WHERE` is on the board, but what arrives is a note.

- When the note's arrival carries its board (the plan's `carries` names the edge), the judge reads the board from it.
- Otherwise only you can judge the board. List the boards, keep those named Ops, and hand over only the notes under one of them (by the arrival's `key`), passing `scoped: true`.
- Without `scoped`, such a listen's verdict is `{ undecided }`. It never runs under every board.
- The plan marks such a step `resolved` when its module says listing the boards again is cheap. `listen-fire` lists them itself, and the embedded host refuses such a listen at save.

**Run a program** with `runMovement({ source, languageVersion, movementName, event, teamId, catalog, credentialIds, limits, costCapMicrodollars, host })`, over `inProcessHost`.

- Pass `readsReturned: true` and the result carries what the function returned, in `returned`; without it the engine is asked nothing of it. A boolean, a number, text or null is itself. A date or a time is its ISO text, as the language holds it. A record is an object of its fields, in the order written, read down to plain data. A list is an array. A file is the file your host made, as in `writes`. A function that returned nothing, parked or was cancelled has no `returned` member, so `'returned' in result` tells a function that returned `null` from one that returned nothing. A function that returned a value the engine cannot hand back has `returnedUnwritable`, the engine's text saying why, and no `returned`; the run still completed. That is a value with no plain form (a function), one nested more than 128 levels deep, or one that would make the result larger than `limits.maxResultBytes` (`MOVEMENT_MAX_RESULT_BYTES`, 64 MiB by default), whose text names that number. The engine stops reading a value once it alone is past that limit, so a value holding the same list many times over costs no more than the limit's worth. Set `MOVEMENT_MAX_RETURNED_DEPTH` to take a deeper value, up to 500 levels, the most the WebAssembly engine can write; a setting above 500, zero, negative or not a number is refused by name. `createEmbeddedHost` refuses such a setting at start even for an embedder that never asks for `returned`.
- A function that waits (`sleep`, an `ask`) parks and returns nothing yet. It needs a `park` slot on the host, as any run that waits does.
- A run through `runMovement` keeps no run row and wakes nothing; what your host keeps of it is what its own slots were handed.
- To start a function with arguments, pass `args` and make each with `argumentOf(value)` (from `public/movement-engine`): `args: [argumentOf(100), argumentOf('PLN')]`. Nothing checks them against the function's parameter types before the run.
- When a delivery starts the run, pass the arrival log's mark from before the delivery as `triggerMark`, so the run's waits read what arrived after it.
- `recording` sets what the run's trace keeps of each step ([run-trace.md](contracts/run-trace.md)). `{ level: 'places' }` adds each step's file and line. `{ level: 'values' }` also adds what each step set or saw, capped. Below `values`, the trace holds no data from the event or your systems. Without `recording`, the trace is as it was before this option existed.

**Keep and continue waiting runs** with `public/run-host`:

- `runParkHost` gives each segment its parks, waits and wakes (the engine's `park` group: `sink`, `waits` and `wake`). A segment is the part of a run between two waits.
- `drainDueTimers` continues the runs whose timer is due, under the run's lease (`withRunLease`). `armTimerWake` sets the run's next timer.
- `logArrivals` keeps what a module says arrived: the log and its `wake_await` rows, in one write. `wakeWait` steps each of those rows on, and `drainOwedRaces` each `settle_race` row.
- `sweepArrivals`, on your schedule, forgets the arrivals no waiting run reads and no running step could still read. Without it the log only grows.

A drain keeps these rules:

- A row whose drain lost the run's lease (`wakeWait` answers `busy`, a drain answers `leaseLost`) goes back as due, not done. The step it claimed waits again for the run's next holder, and only that row's retry continues it.
- Continue only a run that is still parked, read again under its lease. A run that ended continues nothing, and its timer is not set again. A run not yet marked parked is retried.
- A step that ends its run answers the run's settle (`StepOutcome`'s `settle`), and the drain writes it in that step's last write. So a crash never leaves a run parked with nothing to wake it.
- A row released because its run was held elsewhere, or never stepped, is released as `busy` (`WorkQueue.release`'s `why`). A store that counts attempts doesn't count it.
- Each park is its own write, as the engine makes it. Unlike `listen-fire`'s run host, this one doesn't hold a segment's parks to its end.
- Each step ends in one write (`parks.commitSegment`) that finishes the step it resumed and records the races its branch won. So a drain that dies before settling a race leaves it to the run's next drain.

### A refused write

A module can refuse a write for a reason a program may handle: a record under legal hold, say. The module answers the call `write_not_applied` with the reason's kind. A program that wrote `write deal { … } else (why) { … }` then runs its handler, and the engine decides that. Your host passes on what the module sent and judges nothing:

- Copy the module's `code` into `detail.code`.
- Copy the module's `refusal` into `detail.refusal`, with the module's own sentence as its `message`.
- Keep your own text in the failure's `message`; the handler reads the module's.

For a `LegalHold` the host's answer to `adapters.call` is:

```json
{
  "error": {
    "kind": "adapter_error",
    "message": "write_not_applied (LegalHold) — Held for case C-7",
    "name": "WriteRefusedError",
    "detail": {
      "code": "write_not_applied",
      "refusal": { "kind": "LegalHold", "message": "Held for case C-7", "fields": { "Rule": "R-12" } }
    }
  }
}
```

- `fields` is `{}` when the module sent none.
- A host that copies nothing loses only the handler: the run fails with the module's sentence, as before.
- A run that fails because a handler is written and the module refused with a kind its record type never lists ends with `MOVENG_WRITE_REFUSAL_UNDECLARED`, and the error carries `refusedBy`, the `ref` your host gave the refused call. Use it only to report that the write was not applied.
- A run that waits inside a handler continues there and does not send the refused write again. If the module has removed the kind, or a field the rest of the handler reads, the resume is refused by name.

[host-families.md](contracts/host-families.md) has the shapes.

### What a function may do

A host that runs a program's functions directly, for instance as a check that decides whether a button is enabled, needs to know what each one may do before it runs it. Ask the check for the list through the function "Check a program" above names: `checkAnswerInRust({ source, catalog, languageVersion: ENGINE_VERSION, functions: true }).functions`, from `public/movement-engine`. Without `functions: true` the answer has no `functions` member. The language package's own `checkAnswerInRust(source, snapshot, { languageVersion, functions: true })` takes the same option. From Rust, `embed::functions(source, &catalog, LANGUAGE_VERSION)` answers the list, or the problems `embed::check` gives when the check has an error. From the command line, `listen-fire check --functions` prints it, and with `--json` it is a top level `functions` array ([lf-json](lf-json.md)).

Each entry is one top level function of the program, in source order:

```ts
{
  name: 'check',
  parameters: [{ name: 'invoice', type: 'billing-[:Invoice]->' }],  // each type as written, without the brackets
  returns: 'boolean',      // as declared, else the value type the body hands back; absent when it hands back nothing or a record
  exported: true,
  effects: {
    suspends: false,       // it may wait (an await, a race, a plugin that says it waits): a call may give no answer now
    writes: [],            // the connections it creates, updates or deletes records on
    links: [],             // the connections it links or unlinks records on
    reads: ['billing'],
    ai: false,             // it calls a model
    now: true,             // it reads the clock (Date.today)
    fires: [],             // the functions it starts as runs of their own
    complete: true,        // false when some call's target is not known, or the program has an error
  },
}
```

- A parameter a caller may leave out (the last one, written `options?: <…>`) carries `optional: true`; any other parameter has no `optional` member.
- What a function may do includes what every function it calls may do, and what every function it names may do: bound to a name, handed to another function, a list operation or a combinator, or returned, whether or not it is ever called. A function imported from another file is followed into that file, as far down as its own imports go. A library has no release pin of its own: it is checked under the importing program's.
- `suspends` counts a wait written anywhere in the function's text, a closure's included, whether or not that closure is called, as `writes` counts a write.
- A function changes nothing when `writes`, `links` and `fires` are all empty, `suspends` is false and `complete` is true. Use that as the rule for a check. A link changes a connection though it writes no field, so read `links` too. `fires` is listed apart, not folded into `writes`, because the run a `fire` starts is its own: it writes what the fired function writes, after the check has answered.
- `complete: false` means the check could not follow everything the function does, so treat the function as able to do anything. It is false when some call's target is not known: a call to a plugin that declares no `effects`, to a name the check could not resolve, or through a value whose function the check cannot see (a parameter that holds a function, a closure written outside the function, a closure written in place inside another function that a call hands back). A call that hands back a function declared by name is followed to that function. It is false too for a write, link or read whose system the check could not place, and for every function of a program with an error, an error in a file it imports included (the check reports that error as the program's).
- `writes`, `links` and `reads` hold the name of a connection as the program connects it (`crm` in `crm = connect attio using acme`), or a name a plugin declares in its catalog entry, which may be any text (`the web`). The one fixed word a built-in gives is `files`, in `reads`, for `File.read`. Each array is sorted.
- A connection that an imported file connects is named by that file's path as the import writes it, a colon, and the name that file connects it as: `lib/a:crm` for `crm = connect attio using acme` in the file `import { note } from "lib/a"` reads. A library is checked in its own scope and connects its own systems; nothing in it names the importing program's connections, and the same name in two files may be two systems. So a host sees the library's names, each marked with its file. An import names its library by the key the host files it under in the catalog's `files`, compared as written: `lib/a` and `./lib/a` are two keys, so a host that files one library under both sees the same function under two prefixes. A name a plugin declares may itself hold a colon, so a host tells a library's name apart by the program's list of imports, not by the colon.
- `fires` names a function of the program as the `fire` writes it, and a function another file declares as that file's path, a colon, and the name it is declared by there, never an importer's alias: `fire n(t)` after `import { note as n } from "lib/a"` lists `lib/a:note`. That is the file and the name a host's `runs.fire` is handed for the run. A plugin's names are never marked: a plugin is the catalog's, the same in every file.
- A listen's block is not listed: only its listen calls it. Code at the top level of the file (its connections, bindings and listens) is not listed either: only a function is.
- The list is inferred from the function's body; nothing in the language declares it.
- The engine refuses no call by what the function may do. Your host decides, for instance by refusing to use as a check a function that may wait or change anything.

What a host gets when the program does not check, door by door. The engine package, the language package and Rust check one program at a time; `listen-fire check` checks every file of a project.

| the program | the engine package's `checkAnswerInRust` | the language package's `checkAnswerInRust` | Rust `embed::functions` | `listen-fire check --functions` |
|---|---|---|---|---|
| an error in one function | throws `MOVENG_CHECK`, the errors in `details` | the list with the diagnostics; no entry is `complete` | `Err`, the problems | one line for the file, `functions not listed: the file has errors`; in `--json` the file is in `unlistedFiles` |
| a parse error | throws `MOVENG_PARSE` | throws `RustCheckRefused` | `Err`, the parse problem | as for an error |
| a release pin this release refuses | throws `MOVENG_LANGUAGE_VERSION` | no `functions` member; the refusal diagnostic | `Err`, the version problem | the command fails before any file is checked: the refusal on standard error, or in `--json` a document `{ "error" }` with no list |
| two files, one with an error | each file is checked on its own: the one with the error as above, the other's list | the same | the same | the other file's functions listed; the one with the error as above |

A list is never given for a program with an error except by the language package, and there no entry is `complete`. A host never reads "no list" as "no functions".

## 4. The host's slots

A run needs four more things from its host besides your modules: AI models, a judge, storage and files. Each is a slot you fill with your own code, through the embedded host's `engine` and `store` options, or passed to `inProcessHost` directly. A `listen-fire` project has ten such [core slots](core-slots.md), set in `lf.yaml`. The other six are `listen-fire`'s own.

| what | a run uses it for | how you provide it |
|---|---|---|
| AI models | `extract(…)` | An installed models module, such as `models=@lf/anthropic`, through `loadInstalledModules` (`roles`, section 2). Or your own: `llm: pricedModels({ extractCall })`, whose client answers `{ parsedJson }` and may say what the call cost; for Claude, `makeAnthropicExtractCallClient` over `anthropicClient`, from `@listen-fire/anthropic`. |
| A judge | deciding whether a record a program writes is one already there, when the rules alone can't tell | An installed judge module, such as `judge=@lf/model`, which asks the models role. Or your own `llm.arbitrateEntities`. Without either, such a write fails and says so. |
| Storage | runs that wait (`await`, `sleep`) | The embedded host's `store` (below). |
| Files | reading a file's text, and making a file | `files.resolveFileText` (`@listen-fire/file-text` reads PDFs, decks and spreadsheets) and `files.render`. The files a module moves go to an installed files module, such as `files=@lf/s3`, or to your own `fileStore` (section 2). The OCR role does not read a file's text for the engine here: a program's read of a scan gets the text your `resolveFileText` gives, where `listen-fire` asks its OCR role. So the same program can read different text, at a different cost. The OCR role is lent to a TypeScript module you run in process, as `ctx.ocr`, and not to a WebAssembly module. |

### Storage

`memoryRunHostStore` keeps waiting runs within one process. For runs that must outlive a restart, implement `RunHostStore` (`public/run-host`) over your database. It must pass the contract suite in `public/testing`, and the cases for waits there too (`storeWaitsCases`), with the run rows `listen-fire`'s stores keep beside it (`RunRowStore`).

The embedded host's `store.runHost` also needs:

- a delivery's one write (`keepDelivery`, `DeliveryRowStore`);
- marking a delivery's run rows done once they ran (`completeKey`), and forgetting its provider id when they did not (`forgetDeliveryId`);
- starting a run from an arrival in one write with its receipt and its run row (`startArrivalRun`, `ArrivalRunStore`). It answers false, and starts no run, for a receipt the customer's runs took before.

The store also keeps library texts, each once under its hash, and reads them back by it (`sources`).

`unfinishedRuns` and `cancel` need three more methods on `store.runs`. A store without them makes those two fail, naming the method; every other entry works as before.

- `list({ tenant, program })`: every run kept of that program.
- `requestCancel({ runId })`: mark the run as one to cancel. The mark is never removed.
- `cancelRequested({ runId })`: whether the run is marked. A step asks this, so keep it cheap.

A cancel and a wake of the same waiting run can't both win: both take the run's lease in `runHost` first, and the one that gets it decides.

A run that waits for a new record on a module's listenable edge needs the store's waits: an arrival log, and a wait for each run and record, as `listen-fire`'s run host keeps them ([`park.waits`](contracts/host-families.md)). A store without them fails such a run where the awaited record enters it, not at the `await`.

### Keys

Each connection's credential is one entry in your secrets, never shared between customers. `createMemoryVault` (`public/secrets`) keeps them in memory. A real vault implements `SecretsBackend`: it reads a credential, writes a change back at a version, and holds a lock. The contract cases in `public/secrets-testing` test it.

The embedded host refreshes an OAuth 2 credential as its module declares, with the credential's own `client_id` and `client_secret`. It refreshes before a call when the token is about to expire, and when the provider refuses the token, one refresh at a time.

### Write locks

Two runs writing the same record take turns. The default lock is in memory, which holds within one process. Across processes, pass `locks` over your database.

## 5. Limits and the cost cap

A customer's program is code you didn't write. Set every limit, and a cost cap on every run. The embedded host's `limits` takes them all, and puts them on each run:

```ts
limits: {
  maxSteps: 100_000,
  maxTextBytes: 1024 * 1024,
  maxCollectionItems: 10_000,
  maxResultBytes: 4 * 1024 * 1024,
  costCapMicrodollars: 50_000,
  maxSegmentSeconds: 900,
},
```

- `maxSteps` counts the statements and expressions a run evaluates, which bounds its CPU. `maxTextBytes` is one text's size, `maxCollectionItems` one list's or map's size, and `maxResultBytes` the size of the result. Past one, the run fails with `MOVENG_LIMIT_STEPS`, `MOVENG_LIMIT_TEXT_SIZE`, `MOVENG_LIMIT_COLLECTION_SIZE` or `MOVENG_LIMIT_RESULT_SIZE`, and nothing in the program can catch it. A limit you leave out is the engine's default, which is generous.
- `costCapMicrodollars` is the most a run may spend on model calls and priced plugins. Once it is reached, the engine makes no further priced call: the run stops there, parked, and `tick` doesn't continue it. One call already under way can go over by its own cost. There is no cap unless you set one.
- `maxSegmentSeconds` is how long one segment of a run, the part between two waits, may take, including the time your modules take (default 900, or `MOVEMENT_MAX_SEGMENT_SECONDS`). The host keeps this clock, since the engine reads none. Past it, the calls already under way finish, nothing more is asked, and the run fails with `MOVENG_LIMIT_WALL_CLOCK`.
- `cancelCheckEvery` is the most statements a run makes between two checks of whether it was cancelled (default 256). It also checks before every read, write or other call that leaves the run.
- `cancelReadEverySeconds` is how often, at most, those checks read the cancel from your store (default 3). A cancel made in another process that shares your store is noticed up to that late.
- Your modules' own calls aren't priced. A module that pays for a service counts against the cap only if it reports the cost.
- A model ask a module makes is missed by the cap when the module's call then fails or times out, or when the ask is made outside a step; [the models slot](contracts/models-slot.md) says which.

[run-limits.md](contracts/run-limits.md) has the full table.

## 6. Keeping customers apart

- Every run belongs to one customer, and the host answers each of its calls for that customer only.
- A customer's catalog has only that customer's connections, and each credential is kept under an id of its own.
- Before the host builds a module for the credential a run names, it checks that the credential is that customer's. If it isn't, the run is refused (`CredentialNotTenants`). The embedded host checks against the customer's connections. On `inProcessHost` directly, you answer (`credentials.belongsTo`), and a host told nothing refuses every run that names a credential.
- A program reaches the network only through your modules. The engine has no network code, and nothing in the host interface takes a URL from a program.

## 7. Letting an agent write programs

An AI agent, such as Claude or any MCP client, can write your customers' programs for them. It reads the handbook, sees the customer's systems and fields, saves a program (checked first), fixes it and runs it. `@listen-fire/authoring-mcp` serves those tools over MCP. You mount one handler, and it asks you which customer each request is for.

```ts
import http from 'node:http';
import { createAuthoringHandler } from '@listen-fire/authoring-mcp';

const authoring = createAuthoringHandler({
  // Your own auth, on every request, before any tool is listed.
  tenant: async (request) => {
    const tenant = customerOf(request);
    if (tenant === undefined) return { ok: false, status: 401, message: 'sign in first' };
    return {
      ok: true,
      tenant: {
        catalog: async ({ fresh }) => ({
          snapshot: await host.catalog(tenant, { purpose: fresh ? 'now' : 'editing' }),
          connections: await connectionsOf(tenant),
        }),
        programs: programStoreFor(tenant),
        runs: runsFor(tenant), // optional: without it, the four run tools are not offered
      },
    };
  },
});

http.createServer((req, res) => void authoring(req, res)).listen(3700);
```

- **The handler** answers Streamable HTTP without sessions: each request is answered on its own. Mount it at any path, for POST, GET and DELETE.
- **`tenant(request)`** runs first, on every request. Return that customer's functions, or a refusal with a status. A refused request sees no tools. The package only ever gets one customer's functions, so it has no way to reach another customer's.
- **`catalog({ fresh })`** returns what `host.catalog(tenant)` returns, and the customer's connections, each `{ name, system }`, where `system` is its adapter type. `fresh: true` asks for the fields as they are now, so a field the customer just added shows: the tools ask it when the agent starts (getStarted), at every save, and when the agent asks to fetch a system again because the customer says it just changed. `fresh: false` is every other read and check, and may be up to five minutes old (`purpose: 'editing'`), so an agent checking over and over does not call the customer's systems each time.
- **`programs`** lists, gets (by id or by name), saves and deletes. Each save carries the revision the agent read (`revisionOf`, the sha256 of the text). Refuse the save, in the same atomic step as the write, when the stored text's revision differs, and return the stored program. A save also carries the plan of each listen in the text (`listens`), so you can route arrivals without checking it again.
- **`runs`** starts a run of a program on text or files, with a request id so a retry returns the first run. It reads a run's status, lists a program's runs, and reads a run's trace. On the embedded host, `host.run(tenant, { program, text })` starts one.
- **Also optional:** your own checker (the default is this release's), a deeper describe from live module calls (the default answers from the catalog), handbook chapters for your own systems, tools of your own, and one paragraph of instructions for the agent.

The package does the rest: the handbook and its search, a summary of the customer's systems, the check, and diagnostics that name the handbook section showing the fix. A save is refused while the program has errors, unless the agent passes the user's consent. The tool names and descriptions are the same as on the hosted listen-fire platform, so an agent or skill written for one works with the other.

The example mounts the handler at `/customers/:tenant/mcp`, with the customer's API key as a bearer token ([`src/authoring.ts`](../examples/embed-saas/src/authoring.ts)). Its test drives the whole loop over MCP: `getStarted`, a save, a fix with `editAutomation`, a run, and `checkRun` ([`test/authoring.test.ts`](../examples/embed-saas/test/authoring.test.ts)).

## In a Rust program

The engine is also a Rust crate, `listen-fire-engine` ([its README](../crates/movement-engine/README.md), and [`examples/rust-embed`](../examples/rust-embed)). A Rust program that keeps pieces of listen-fire inside its own file format (a condition in a state machine, say) checks and runs them through [`listen_fire::fragment`](embedding-fragments.md). The rules above hold there too:

- An arrival is `Arrival::new(adapter, edge, Landing::new(recordType, fields))`, then `.about(..)` and `.occurred_at(..)`. `RunInput::new` takes it as the run's event.
- `Listen::judge` reads the same `scoped` flag (`PlanArrival::scoped`).
- `Store` requires `save_source` and `load_source`. An implementation without them doesn't compile.
- A run that waits for a new record on a module's listenable edge needs the store's waits: `wait_mark`, `open_wait`, `wait_arrivals`, `note_arrival`, `commit_wait_park` and `wake_wait`.
- When a delivery starts a run, pass the arrival log's mark as `RunInput.trigger_mark`.
- Set what the trace records with `RunInput::recording(Recording::places())`. It is absent by default.

## Before you go to production

The example keeps everything in one process, in memory. A restart forgets its connections, programs and waiting runs. Before production, you replace:

- the in-memory store, with one over your database;
- the in-memory module state, with `postgresModuleState` or a store of your own that passes `checkModuleStateStore`;
- the in-memory vault, with a real one, and the in-memory write locks, with locks over your database;
- the example's own reports of each company it creates (`companyArrived`), with reports of what your product and your providers' webhooks say happened;
- the customer's API key on the MCP endpoint, with your real auth.

The example calls Claude when `ANTHROPIC_API_KEY` is set. Its tests use a fake model.
