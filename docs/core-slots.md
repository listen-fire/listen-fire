# Core slots

A new project keeps its runs in a SQLite file and keeps files under `.lf/files/`. To use `extract(…)`, you add a models module, such as Anthropic's. You can keep runs in Postgres instead, use Gemini or OpenAI, or keep files in a bucket. Each of these is a slot, and you choose the module that fills it under `core:` in `lf.yaml`:

```yaml
core:
  store: "@builtin/postgres"   # a slot omitted keeps its default
```

A value under `core:` is the plain name, because the key gives the role. Writing the role there, `store: "store=@builtin/postgres"`, is refused with what to write: `lf.yaml: core.store: write "@builtin/postgres": the key gives the role. (MODULE_NAME_INVALID)`.

## The slots

| slot | what it decides | default | other modules |
|---|---|---|---|
| `store` | where your runs are kept, with the runs that are waiting and the work queued for workers | `@builtin/sqlite`, in `.lf/state.db` | `@builtin/postgres` |
| `models` | which AI models answer `extract(…)` | empty: a program that asks a model is refused before it runs, and the error names the commands that fill the slot | `models=@lf/anthropic`, `models=@lf/openai` or `models=@lf/gemini`, installed modules ([below](#a-slot-filled-by-an-installed-module)); `@listen-fire/models` for Claude on Vertex or Gemini on Google Cloud (an npm package in a repository of its own, which runs under Node) |
| `files` | where the files a run stores are kept | `@builtin/local`, in `.lf/files/` | `@listen-fire/s3-files` (an npm package in a repository of its own): a bucket on AWS S3, Google Cloud Storage, Cloudflare R2 or MinIO |
| `judge` | whether a record you write is one that is already there, when the rules can't tell | `@builtin/none`, which never decides, so an unclear match creates a new record | `judge=@lf/model`, an installed module that asks the models slot's module ([below](#a-slot-filled-by-an-installed-module)) |
| `limiter` | how fast calls go to each system and model, to stay inside the provider's limits | `@builtin/memory`, counting inside one listen-fire process | `limiter=@lf/postgres`: one count for all your workers, an installed module ([below](#a-slot-filled-by-an-installed-module)) |
| `ocr` | the text of a scanned PDF or an image, for `extract(…)`, `File.read` and a plugin's `ctx.ocr` ([ocr-slot.md](contracts/ocr-slot.md)) | empty: a file with no text can't be read, and the error says the slot is empty | `@listen-fire/document-ai` (Google Document AI), or `@listen-fire/models` on Gemini |
| `wake` | starting a worker as soon as work is due ([wake-slot.md](contracts/wake-slot.md)) | empty: work waits for the next scheduled `listen-fire drain` | `@listen-fire/wake-cloud-tasks` (an npm package in a repository of its own), which starts a Cloud Run job through Google Cloud Tasks |
| `secrets` | where credentials are kept: the ones your programs use, each module's install, and each slot module's settings | `@builtin/file`: the secrets file, plain or SOPS, and its lock file | a vault module, such as the platform's credential store or a cloud secret manager |
| `movements` | where your program files are read from | `@builtin/folder`: the movements folder `lf.yaml` names | the platform's store, one for each tenant |
| `browser` | a real web page a module can drive, such as a deck behind a sign-in or a viewer that draws with script ([browser-slot.md](contracts/browser-slot.md)) | empty: a module that asks for a page is refused | `@lf/chromium`, in the platform's api image |

## Changing a slot

1. Name the module under `core:` in `lf.yaml`. A default needs no line.
2. Run `listen-fire connect <role>=<module>`, as in the examples below. It asks for each setting the module has no default for (give the others with `--setting <name>=<value>`), keeps them in your secrets file, and runs the module's setup. The Postgres store, for example, creates and migrates its own `lf` schema.

```
listen-fire connect                             # lists the modules listen-fire knows, and which are set up
listen-fire connect models=@lf/anthropic       # after listen-fire add models=@lf/anthropic; asks for api_key
listen-fire connect store=@builtin/postgres     # asks for url (postgres://…?sslmode=verify-full), creates the schema
```

The settings are kept under an entry named after the role and the module without its scope: `store=@builtin/postgres` is `store_postgres`. When two entries say they are for one installed module, listen-fire reads one, and `listen-fire check` warns about the other (`SECRETS_ENTRY_UNREAD`). In containers and CI, set them as environment variables instead of keeping a file:

```
LF_SECRET__STORE_POSTGRES__MODULE=store=@builtin/postgres
LF_SECRET__STORE_POSTGRES__URL=postgres://…?sslmode=verify-full
```

`listen-fire --store <state.db | postgres://…>` uses another store for one command.

An address's `sslmode` is read one way, for the store and for the Postgres limiter: no `sslmode` reads as `verify-full`; `prefer`, `require`, `verify-ca` and `verify-full` all require TLS and check the certificate's chain and host name; plain text is sent only when the address says `sslmode=disable`; any other value is refused by name. A database without TLS needs `?sslmode=disable`. The store's address also takes `sslrootcert=/path/ca.pem` to verify against your own certificate authority.

Each slot takes only a module made for it. `listen-fire check` and `listen-fire run` refuse any other, and say which slot it is for.

You can write a module for any slot. Its `lf-external.yaml` says `kind: core`, and listen-fire starts it from its `command` or reaches it at its `url`. [The contracts](contracts/README.md) give each slot's wire, such as [the store's](contracts/store-slot.md), [the files slot's](contracts/files-slot.md) and [the wake's](contracts/wake-slot.md).

## Names

A slot's role is the key under `core:`. In a command, in `lf.lock` and in a folder name, a module that fills a role is written `role=@scope/name`:

```yaml
core:
  store: "@builtin/postgres"      # under core:, the key is the role
```

```
listen-fire connect store=@builtin/postgres   # elsewhere, role=@scope/name
```

- The roles are `models`, `judge`, `store`, `files`, `limiter`, `browser`, `wake`, `ocr`, `secrets` and `movements`.
- The parts built into listen-fire have names under `@builtin/`. A module that is added, installed or published takes another scope. listen-fire refuses a name under `@builtin/` there (`MODULE_NAME_RESERVED`).
- A module that fills a role and an adapter can have the same scope and name: `limiter=@acme/postgres` and `@acme/postgres` can be in one project.
- A module of your own in the externals folder (`kind: core` in its `lf-external.yaml`) keeps its plain name, such as `acme_wake`. Its `name:` is a bare word or a module name, `@scope/name`, and is never under `@builtin/` (`MODULE_NAME_RESERVED`). A `name:` that starts with `@` and is not a module name is `MODULE_NAME_INVALID`.
- Two modules that would read one secrets entry are refused when the project loads (`MODULE_NAME_TAKEN`). A module of your own named `postgres` and the installed adapter `@lf/postgres` are two such modules, so rename yours.
- A module can be added under a role, and is stored under its written name. This release runs and publishes one in the limiter, models, judge, ocr and files roles ([A module that fills a role](contracts/role-modules.md), [Writing a module](writing-a-module.md#a-module-that-fills-a-role)).

## Models from another vendor

Name the vendor by the module you install: `models=@lf/anthropic` for Claude, `models=@lf/openai` for OpenAI and `models=@lf/gemini` for Gemini with a Gemini API key. You need no Node for them.

- Your programs keep their model names (`sonnet`, `claude-opus-5`), and the module sends each one to a model of its vendor. With OpenAI and Gemini, every name goes to one model, `model` (by default `gpt-5-mini` or `gemini-3.8-flash`), unless `model_map` sends it elsewhere.
- Each answer is priced, so `maxRunCostUsd` counts these calls too. listen-fire refuses a call whose prompt alone costs more than the run has left.
- Claude on Vertex, and Gemini on Google Cloud without a key, still need `@listen-fire/models`, an npm package in a repository of its own that runs under Node. Install it as its README says, into `externals/models`, name it with `core: { models: models }`, and run `listen-fire connect models`, which asks for `vendor` and its credentials.
- The judge asks the models slot's module, so it needs no key of its own. With the judge left as `@builtin/none`, no model is asked. To have a model decide, run `listen-fire add judge=@lf/model` and write `core: { judge: "@lf/model" }`.

## The limiter

Every call to a module and every model request waits until the limiter lets it through.

- A module states its provider's limits in its manifest. Each limit counts per credential, per module, per install or per team:

  ```json
  "limits": [
    { "scope": "credential", "calls": 100, "per": "10s" },
    { "scope": "module", "concurrent": 4 }
  ]
  ```

- When a provider's answer carries `retryAfter` (in seconds), every call with that credential waits that long.
- The models modules send at most 8 requests at once for each credential. A request keeps its place through its retries.
- `@builtin/memory` counts inside one listen-fire process, so two workers draining one store each keep their own count. `limiter=@lf/postgres` keeps one count in Postgres for all of them ([below](#a-slot-filled-by-an-installed-module); [deploy/lf](../deploy/lf/README.md) shows the settings). A module of your own speaks [the limiter's wire](contracts/limiter-slot.md).
- A limit of `calls` per `per` is a token bucket, in every limiter. For "900 a minute", 95% of the calls are usable (855). A quarter of those go at once (213.75), and the rest refill steadily (641.25 a minute), so no minute passes more than 854. A module may set how many go at once with `burst`. [The limiter's contract](contracts/limiter-slot.md#running-a-fleet-on-it) has the rules, and what to do when workers on two releases run together.
- A limiter changes how long a call waits, never what a program does.

## A slot filled by an installed module

The limiter, the models and the judge slots take a module you install from the registry. The module is a WebAssembly file that listen-fire loads into its own process, so it needs no Node.

```
listen-fire add limiter=@lf/postgres        # fetches it into lf-modules/ and pins it in lf.lock
listen-fire connect limiter=@lf/postgres    # asks for url (and schema, lf_tls_roots), writes the entry limiter_postgres, creates its tables
```

```yaml
core:
  limiter: "@lf/postgres"
```

- The module reaches your database over a connection listen-fire lends it, and only to the address in its `url` setting ([the lent connection](contracts/lent-connection.md)).
- In containers and CI, set the entry from the environment: `LF_SECRET__LIMITER_POSTGRES__MODULE=limiter=@lf/postgres` and `LF_SECRET__LIMITER_POSTGRES__URL=postgres://…?sslmode=verify-full`.
- A project that still names the Node limiter, `core: { limiter: postgres_limiter }`, is refused with these two commands (`LIMITER_NODE_RETIRED`).
- What the module declares, how it is checked, loaded and kept, and every refusal: [A module that fills a role](contracts/role-modules.md).

A models module is added and connected the same way. It is given the API key of every project that connects it, so install one only from a publisher you trust with those keys. One loaded copy answers all the model calls of a project, side by side.

```
listen-fire add models=@lf/anthropic        # or models=@lf/openai, models=@lf/gemini
listen-fire connect models=@lf/anthropic    # asks for api_key, writes the entry models_anthropic
```

```yaml
core:
  models: "@lf/anthropic"
```

- In containers and CI: `LF_SECRET__MODELS_ANTHROPIC__MODULE=models=@lf/anthropic` and `LF_SECRET__MODELS_ANTHROPIC__API_KEY=…`.
- A module you add and do not connect is refused before any run. The message starts with what is missing and gives the command to run: `the models role's module models=@lf/anthropic has no value for its setting api_key (Anthropic API key): run listen-fire connect models=@lf/anthropic (or set LF_SECRET__<ENTRY>__API_KEY on an entry whose module is models=@lf/anthropic) (ROLE_MODULE_NOT_READY)`. It is refused only when the project asks a model, which is when one of these holds:
  - a program has an `extract` or `extractOne`;
  - the judge declares `models`;
  - a program uses a module that declares `models` (an `lf-external.yaml` with `capabilities: [models]`, or a component whose manifest lists it).
- A program that asks a model while nothing fills the slot is refused by `check` and before any run, at the line that asks: `named.mvt:15:10: this program asks a model (extractOne), and nothing fills the models role: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" } (MODELS_ROLE_EMPTY)`. A program that asks no model runs without one.
- A model call that passes its time limit (600 seconds) is failed with `the module did not answer within 600s`. The module's copy takes no new call, and the next call starts in a fresh copy. The request already sent goes on until the copy's other calls end, so a retry can run beside it for that long.
- When a vendor reports no token counts for a call, its usage and cost read zero, and its answer is kept.
- A models module removes plain copies of its key from a vendor's error text. A vendor, or whatever answers at your `base_url_override`, that sends the key back encoded is not caught, and that text reaches the run's record.
- `base_url_override` lends the module one origin: its scheme, host and port, on any path.

The judge is added the same way, with `listen-fire add judge=@lf/model` and `core: { judge: "@lf/model" }`. It has no settings to connect.

- When a fuzzy write finds several candidates, the judge asks the models slot's module which one is the record.
- listen-fire adds the cost of each question to the run that asked, and checks the run's cap before each one. A run over its cap is parked. A judgment can pass the cap by the calls already in flight, at most 4, as a program's parallel model calls can.
- The judge is not handed the cost of the calls it asks. A cost it reports on its own answer is its own extra cost.
- A judgment ends by one deadline, 615 seconds, counted from when the judgment gets its turn. A call still running then is charged to the run when it ends, if the run is still open. Otherwise listen-fire writes one line to the error output. A call still running when listen-fire exits leaves one line too, naming the judge and the run.
- A second run's judgment waits for the first's. A judge that computes without pause holds the other runs' judgments until its own judgment's deadline passes (615 seconds), and then listen-fire stops that copy.
- A project that names `@listen-fire/judge-llm` or `@lf/judge-llm` under `core: { judge: … }`, as the bundle of a release before 0.18 allowed, is refused with the two steps that replace it (`MODULE_NOT_INSTALLED`).

Every installed module is held to 1 GiB of memory for each loaded copy, and to at most 1,000 log lines for each call. A call that passes its deadline leaves its copy to finish its other calls, and the next call starts in a fresh copy ([what every loaded module is held to](contracts/role-modules.md#what-every-loaded-module-is-held-to)).

### A slot filled by a Node module

A few modules are not WebAssembly: each is a Node program that listen-fire starts as a process of its own. The modules list holds one as an npm package, and `add` installs it with your own npm.

```
listen-fire add ocr=@acme/doc        # prints what it is and asks; --yes answers for a script
listen-fire connect ocr=@acme/doc
```

```yaml
core:
  ocr: "@acme/doc"
```

- Before it asks, `add` prints a warning: how many packages npm will install and how large they are, the Node it needs, the hosts its author says it reaches, where it was built, and that listen-fire does not limit what it does. It can reach any address, read and write any file your user can, and start other programs ([the warning, line by line](contracts/module-lock.md#the-warning)).
- With no terminal and no `--yes`, `add` is refused before npm runs.
- `listen-fire modules show ocr=@acme/doc` prints the same facts without the question, and `--packages` lists every package.
- A Node module's answer is held to the same size limit as a WebAssembly module's, in every role except store and movements ([run limits](contracts/run-limits.md)).
- A module that signs with a Google service account's key itself says so in that warning. `@listen-fire/document-ai`, `@listen-fire/models` and `@listen-fire/wake-cloud-tasks` do.
- What is and is not held for a role filled this way: [a role filled by a Node module](contracts/role-modules.md#a-role-filled-by-a-node-module).
- The modules this page names as npm packages in a repository of their own are installed as their README says until the list holds them.

## OCR

A deck of screenshots saved as a PDF has no text of its own. Name an OCR module, and `extract(…)` reads it with no change to your program:

```yaml
core:
  ocr: document_ai
```

- listen-fire reads a PDF's own text first. A PDF goes to the OCR module only when its text is too thin: fewer than 50 non-whitespace characters a page, so page numbers stamped on a scan don't count. An image always goes.
- `@listen-fire/document-ai` (an npm package in a repository of its own) reads with Google Document AI. Install it as its README says, into `externals/document_ai`, and run `listen-fire connect document_ai`. A long file needs its `bucket` setting.
- `@listen-fire/models` reads files on Gemini as a second install, `models_ocr`.
- Each read reports its cost, which counts against `maxRunCostUsd` as a model call does. When the module publishes a price per page, a read the run can't afford is refused before it is made.
- A plugin asks for OCR through `ctx.ocr`. `@lf/web` reads the PDFs linked from a message this way.
- With the slot empty, a scanned file can't be read, and the error says why.

## The wake

On cloud compute that scales to zero, no worker runs between jobs. A wake module starts a worker (`listen-fire drain --until-idle`) as soon as work is due:

```yaml
core:
  wake: acme_wake
```

- listen-fire tells the module "ready now" when it queues work, and "ready at T" when it sets a timer or schedules a poll or a retry.
- listen-fire tells it after the work is saved. If that call fails, listen-fire logs it and the work stays queued. Keep a worker running on a schedule, every minute, to pick up anything missed.
- Use it with `listen-fire serve --doors-only`, which queues each webhook. The wake then starts a worker for it.
- listen-fire has no wake built in. A module of your own speaks [the wake's wire](contracts/wake-slot.md), and the conformance cases there check it. `listen-fire --contract-wake-slot --dir <project>` serves your project's wake module for those cases.
- `@listen-fire/wake-cloud-tasks` (an npm package in a repository of its own) works on Google Cloud: each wake becomes a Cloud Tasks task that starts a Cloud Run drain job. With it, the scheduled worker only needs to run hourly.

## Secrets

Every credential listen-fire reads, refreshes or saves goes through the secrets slot. A module of your own speaks [the secrets wire and passes its cases](contracts/secrets-slot.md).

- `@builtin/file` keeps them in the secrets file: `LF_SECRETS_FILE` if you set it, else `.lf/secrets.yaml`, else `~/.config/lf/secrets.yaml`. A SOPS file is read with `sops -d`. A refreshed token is written back into the file, with its comments kept. Two listen-fire processes take turns on one credential through its own lock file beside the secrets file, so refreshing one credential does not hold up another. The lock is the operating system's lock on that file, so a secrets file in a folder that does not support file locks, such as some network shares, refuses the refresh or change by name rather than run it unlocked. A listen-fire 0.17 does not take the same locks, so a 0.17 and a 0.18 on one secrets file do not lock each other out: one credential may be exchanged twice and a write to another entry may be lost. Do not run both against one secrets file at the same time.
- A module in the slot keeps them instead. listen-fire lists what it holds, reads an entry, writes it back by version, and holds a lease on it while a refresh uses its token. Two listen-fire processes on one module refresh a token only once between them.
- `LF_SECRET__<CREDENTIAL>__<FIELD>` overrides one field of what any module holds.
- You can make a whole entry from the environment, and say what it is for as the file does:
  - `LF_SECRET__<ENTRY>__EXTERNAL=<module>` makes a credential (`external:` in the file), which a program names after `using`.
  - `LF_SECRET__<ENTRY>__MODULE=<module>` makes a module's install (`module:` in the file): its server secret and its settings, as `listen-fire connect` writes them.
  - Setting both for one entry is refused.
- `listen-fire connect`, `listen-fire credential` and webhook registration save whole entries through the module.
- A module that can't save (its credentials come from somewhere listen-fire can't write) answers `read_only` with a reason. listen-fire then writes nothing and exits 2: `<module> holds its credentials read-only: <reason>. Add it where it lives.` A webhook's registration adds `Register the webhook where the credentials live.` A refreshed token is still written back: only whole entries are read-only.
- `listen-fire credential add` and `update` ask the module whether it can save (`secrets.assertWritable`) before the provider's sign-in, so a read-only module refuses before you are sent anywhere.
- A secrets module's own settings come from `LF_SECRET__…` or the secrets file, never from the module itself. Run `listen-fire connect <module>` before you name it in `core:`. A project that names a secrets module with no settings in either place is refused as it loads.
- listen-fire refreshes tokens itself. The module only stores them.
- Signing in (`listen-fire credential add`) also runs in listen-fire, whatever module stores the result. The provider's OAuth app must have listen-fire's redirect URI registered, and `listen-fire connect` prints the URI to register.
  - Under `--public`, the URI is `<publicUrl>/oauth/callback`, answered by `listen-fire serve`.
  - When something else holds the registered callback, such as a platform in front of your workers, set `oauth: { redirectUri: https://… }` in `lf.yaml`. listen-fire sends that URI when it asks for authorization and when it exchanges the code. The relay forwards the provider's `code` and `state` to `GET /oauth/callback` on `listen-fire serve`, which finds the waiting command by `state`.
- In a cloud deployment, the module and its settings come from the environment, never a file: `core: { secrets: <module> }` in `lf.yaml`, `LF_SECRET__<MODULE>__EXTERNAL=<module>`, and each setting as `LF_SECRET__<MODULE>__<SETTING>` ([deploy/lf](../deploy/lf/README.md#the-secrets-module)). Your credentials then live in the module, and `LF_SECRET__<CREDENTIAL>__<FIELD>` still overrides them.
- `listen-fire --contract-secrets-slot --dir <project>` serves your project's secrets module for the conformance cases.

## Movements

Every program file listen-fire reads comes through the movements slot. `lf.yaml` and the externals folder are always read from disk. A module of your own speaks [the movements wire and passes its cases](contracts/movements-slot.md).

- `@builtin/folder` reads the movements folder `lf.yaml` names: every `.mvt` file under it, each folder's entries in sorted order, folders depth first.
- A module in the slot gives the files by their path under that folder (`orders/sync.mvt`). listen-fire lists them, sorts the list into the same order as the folder walk, and reads each one. No folder needs to exist on disk, and messages still name each file as if it were in one.
- listen-fire reads the files when a command opens your project. It doesn't read a file again when it already has that version, so one command reads each file once.
- `listen-fire serve` and `listen-fire drain` follow the module's `movements.watch` events and read only what changed. The folder module uses the operating system's file watcher. A module that doesn't answer `watch` is refused, and the error names it. `LF_MOVEMENTS_REFRESH_MS` (default 5000) is the pause after a module that answers at once with no events.
- When the files change, listen-fire checks the new set before it uses it.
  - It picks up changed, added and removed files, and starts any new module they import.
  - A module that no file imports any more stops once the runs that began before the change are done with it.
  - If the new set doesn't pass the check, listen-fire prints the errors once and keeps running the old set.
  - Under `listen-fire serve`, a module's webhook is registered for the events the new listens need, and removed once none needs it.
- `listen-fire upgrade` and `listen-fire init` write program files through the module, by version. A file that changed since listen-fire read it is reported and left alone (`changed since listen-fire read it; nothing written`), and `listen-fire upgrade` then leaves the project's `engine:` where it was. `listen-fire init` writes its starter program through the module only when `lf.yaml` already names a movements module. Otherwise it makes the folder.
- A module that keeps the files where listen-fire can't change them answers `read_only` with a reason. `listen-fire upgrade` and `listen-fire init` then write nothing and exit 2: `<module> holds the project's movements read-only: <reason>. Change them where they live.`
- A movements module's own settings come from `LF_SECRET__…` or the secrets file, never from the secrets slot. Run `listen-fire connect <module>` before you name it in `core:`. A project that names a movements module with no settings in either place is refused as it loads.
- One listen-fire process serves one tenant. A platform that runs listen-fire for many tenants starts a process for each, and sets its tenant with `LF_SECRET__<MODULE>__TENANT=<id>` beside `LF_SECRET__<MODULE>__EXTERNAL=<module>`. The module declares `tenant` among its settings, listen-fire sends the settings with every request, and the module keeps each call to that tenant's files. In a cloud deployment the module and its settings come from the environment ([deploy/lf](../deploy/lf/README.md#the-movements-module)).
- `listen-fire --contract-movements-slot --dir <project>` serves your project's movements module for the conformance cases.

## Embedding

When you run the engine inside your own product, you fill four of these slots with your own code: models, judge, store and files. The others belong to the `listen-fire` command, and in your product, turning a file into text is your own code, OCR included. [`embedding.md`](embedding.md#4-the-hosts-slots) shows how.
