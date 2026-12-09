# Getting started with `listen-fire`

You want a job done whenever something happens in the systems you use: a company is added to your CRM, an email arrives, a payment fails. With `listen-fire`, you write that job as a short program in a project folder, and it runs on your machine each time.

Install `listen-fire` with the [installer](../README.md#fastest-path-to-a-first-run) or `cargo install listen-fire`. From a clone, `cargo build --release -p listen-fire` builds it as `target/release/listen-fire`.

## 1. Make a project

```
listen-fire init my-project && cd my-project
listen-fire check
listen-fire run hello
```

```
$ listen-fire run hello
run 32bc… hello:hello completed — 0 write(s), 0 trace entries
  returned "Hello, Ada!"
```

`listen-fire init` makes:

- `lf.yaml`, the project's settings;
- `movements/hello.mvt`, a starter program that runs when you ask it to;
- `externals/`, where the systems you connect are installed;
- `.lf/`, where your runs and keys are kept, out of git.

It never overwrites a file that is already there.

The `core:` section of `lf.yaml` chooses where runs are stored, which AI models answer, how two records are judged the same, and where files go ([changing them](core-slots.md)). The defaults need no setup.

[`examples/lf-acme`](../examples/lf-acme) is a finished project to read or copy. It has one program, a small CRM to run it against, and sample keys: copy `secrets.example.yaml` to `.lf/secrets.yaml`.

## 2. Write a program

A program is a `.mvt` file in `movements/`. It listens for something to happen, then runs a function. This one runs each time someone creates a company in the small CRM of `examples/lf-acme`, and writes a welcome back to it:

```
crm = connect #acme_crm using acme

listen to crm-[c:Company]-> fire welcome {
  write crm-[:Company]-> { Name: "Welcome ${c.Name}" }
}
```

The first line connects the CRM with the credential called `acme` (sections 3 and 4 set both up). The block after `fire welcome` runs with the new company as `c`. To fire one function from several listens, declare it with `function` and have each listen fire it by name: `listen to crm-[:Company]-> fire welcome`.

Two sources are built in, so a program uses them without `connect`: `manual`, a run you start by hand, and `cron`, a schedule.

```
listen to manual-[run:Invocations]-> fire hello {
  return "Hello, ${run.`Run by (name)`}!"
}

listen to cron-[t:Ticks WHERE t.Schedule == "0 9 * * 1"]-> fire digest {
  return t.`Fired at`
}
```

`listen-fire run hello` runs the first. The second runs every Monday at 09:00 UTC while `listen-fire serve` or `listen-fire drain` is running (section 6).

Some systems send no webhooks: Granola, Evertrace, Dealroom and GitHub's notifications. listen-fire polls them, asking for new records on a timer, and you listen to them the same way: `listen to granola-[n:Meetings WHERE n.Folders CONTAINS "deals"]-> fire summarise`.

Run `listen-fire check` after every edit. It lists each mistake with its file and line. Fix them before you run.

## 3. Connect a system

Each system you connect is a module: a small separate program that listen-fire starts for you. A module is installed as a folder in `externals/`, holding an `lf-external.yaml` that says how to start it or where to reach it. `listen-fire connect` writes that folder.

```
listen-fire modules                  # the modules you can install, and the ones this project has
listen-fire modules show <module>    # what a program can read, write and listen to through one module
listen-fire connect <module>         # install it, and answer its setup questions
listen-fire modules test <module>    # for a module's author: run it against its fake, with the vendor's answers broken one way at a time
```

Read `modules show` before you write a program against a module. It lists:

- the record types you can read, with their fields and edges;
- whether you can write to it (you can only read from `@lf/stripe`);
- what a program can listen to;
- the credential it needs, and the command that sets it up.

Some modules take their record types from your own account, such as Airtable's tables or a spreadsheet's tabs. For those, `modules show` says so, and `listen-fire catalog` shows the types once you have added a credential.

### Reading the listing

Each edge in the listing is written as you would follow it in a program, then the record type it leads to:

```
-[:Messages]-> Message [r w u fires]: Message, File, Blocks, Buttons, Topic
```

The marks in brackets say what you can do along the edge. An edge with no marks can only be read.

- `r`: read along it.
- `w`: create a record along it.
- `u`: change a record it leads to, in place (`write t { … }`).
- `fires`: a listen can start on it.

After the colon come the fields a write takes. A field is written `Name! text`, with its type as a program writes one (`text[]`, `text | null`, `"open" | "paid"`). `!` means a write must give it, `*` that it identifies the record, and `~` that a write cannot set it.

### Your project's catalog

`listen-fire catalog` prints the same listing for each connection in your project, one for each credential you have added. It includes the types that come from your account (an MCP server's tools, your CRM's fields), and the `connect` line to paste into a program. `--json` prints the snapshot that `listen-fire check` checks your programs against.

To look at one place, give `catalog` an address, written as a program writes it:

```
listen-fire catalog '@lf/slack:team_workspace'                              # one connection
listen-fire catalog '@lf/slack:team_workspace-[:Channels]->-[:Messages]->'  # one place: its fields, and each edge leaving it
listen-fire catalog '#acme_crm:acme-[:Company]->'                           # a module of your own
listen-fire catalog '@lf/airtable:acme { base: "Ops" }-[:Tasks]->'          # a connection that starts at one base
```

A step in an address can have a `WHERE` that compares with literal values. If you misspell an edge, `catalog` lists the edges that are there and exits 1. Use single quotes: in double quotes, your shell runs a backticked edge name as a command.

### Setting up without questions

`listen-fire connect <module> --yes` asks nothing, so it works in scripts and CI. Give each answer as a flag: `--setting <name>=<value>`, `--client-id`, `--client-secret`, `--redirect-port`, `--server-secret` or `--webhook-secret`. If you leave out the webhook secret, one is generated. If any other answer is missing, the command names the flag it needs and writes nothing. `modules show` prints the whole command under `set up`.

`ai(…)` and `extract(…)` call AI models. `listen-fire connect @lf/anthropic` stores your Anthropic API key.

To point a module at a fake or a proxy instead of the real provider, add `--base-url <url>`, and `--oauth-authorize-url` and `--oauth-token-url` for its sign in. [`examples/lf-attio`](../examples/lf-attio) walks through Attio end to end, against real Attio or a fake one.

### Modules from a registry

No module is published to the registry yet, and the modules that come with listen-fire need no `add`. This section describes the commands as they work for a published module.

A module that is not bundled with listen-fire comes from a container registry. `listen-fire add` fetches it into the project and pins it. `@0.14` takes the newest 0.14 release; with no version, `add` takes the newest release.

```
$ listen-fire add @lf/airtable@0.14
@lf/airtable 0.14.3, from ghcr.io/listen-fire/modules/airtable
It runs inside listen-fire as a WebAssembly module.
It may send requests to: api.airtable.com
It may also send requests to any address you give it when you connect it.
Add it? [y/N]: y
added @lf/airtable 0.14.3 in lf-modules/@lf/airtable (lf.lock pins it)
next: listen-fire connect @lf/airtable
```

- `add` shows what the module may reach before it fetches the file. On a terminal it asks first; `--yes` skips the question.
- Commit `lf.lock`. It records each module's version and checksum.
- Do not commit `lf-modules/`. It holds the files, and listen-fire lists it in `.gitignore` when it first writes a module there. If `.gitignore` is a link or cannot be read, listen-fire leaves it as it is and says so.
- `listen-fire install` makes `lf-modules/` match `lf.lock`. It fetches what is missing or altered, and removes a module folder the lock does not name.
- In CI or a Dockerfile, run `listen-fire install --frozen`. It never changes `lf.lock`. If a hand edit or a merge left the file needing a rewrite, it fails: run `listen-fire install` on your machine and commit the result.
- `listen-fire check` verifies `lf-modules/` against `lf.lock` without the network.
- `listen-fire update` moves each module to the newest version in its range. It does not take a version that may reach a new host: it names the version and exits 1, and `listen-fire add <module>@<version>` accepts it. `update --dry-run` shows what would change.
- `listen-fire remove <module>` takes a module out of `lf-modules/` and `lf.lock`.
- A bundled module needs no `add`. Adding one pins that version in place of the bundled copy.
- A module can need a newer listen-fire than yours. `add` refuses it before fetching the file, and says to upgrade listen-fire or add an earlier version.
- A private registry needs a token in `LF_REGISTRY_TOKEN_<HOST>`: the registry's host in upper case, with `.` written `_`, `-` written `__`, and the `:` before a port written `___`. For `ghcr.io` it is `LF_REGISTRY_TOKEN_GHCR_IO`.
- Modules under `@lf/` come from `ghcr.io/listen-fire/modules`. To take them from your own copy of that registry, set `LF_REGISTRY_BASE` to its address wherever `add`, `install` or `update` run. A module under `@lf/` is accepted from no other address.

#### Publishing a module

This is for the author of a module. A program never needs it.

**Build the module.** Its `package.json` gives the module's registry name in `lf.name` and the built file in `lf.component`. The module's source is `component.ts`, beside `package.json`. It wraps a module written with the module kit, as `test-modules/pipedrive/component.ts` does. [The embedding guide](embedding.md#1-your-product-as-a-module) shows how to write one, and [the adapter protocol](contracts/adapter-protocol.md#a-module-as-a-webassembly-component) how it runs as a component.

```json
{
  "version": "0.14.0",
  "scripts": { "build:component": "lf-build-component" },
  "lf": {
    "name": "@lf/pipedrive",
    "component": "dist/pipedrive.wasm",
    "reaches": ["api.pipedrive.com"]
  },
  "dependencies": {
    "@listen-fire/module-kit": "<the module kit's current version>"
  },
  "devDependencies": {
    "componentize-qjs": "0.6.1",
    "esbuild": "0.27.4"
  }
}
```

The name rule: the module's manifest states an adapter type, and it must equal the name a program connects the module by. That name is the part of `lf.name` after the last `/`, with every character that is not a letter, a digit or `_` written `_`. For `@lf/pipedrive` it is `pipedrive`, so the module states the adapter type `pipedrive`, not `@lf/pipedrive`.

- `lf-build-component` comes with `@listen-fire/module-kit`. Run it in the module's folder, or give it the folder. The kit's version in the block is a placeholder: write the version you install. This repository's own modules write `workspace:^` there.
- It needs esbuild and componentize-qjs, which the kit does not install. Add both to the module's own `devDependencies`. If one is missing, the command names it and prints how to add it.

**Check, then publish.** `--dry-run` reads the folder, starts the module once and prints what it would send. It sends nothing and needs no token.

```
$ listen-fire modules publish pipedrive --dry-run
@lf/pipedrive 0.14.0, to ghcr.io/listen-fire/modules/pipedrive
It runs inside listen-fire as a WebAssembly module. It needs adapter protocol 2.<minor>.
It may send requests to: api.pipedrive.com
Its file is <size> MB, checksum sha256:<first 12 hex characters>.
Nothing was published (--dry-run).
```

Leave out `--dry-run` to publish. It then prints `published <name> <version> to <address>`, the file's checksum, and the `add` command that fetches it.

- The token goes in `LF_REGISTRY_TOKEN_<HOST>`, formed as for reading (above). For `ghcr.io` it is `LF_REGISTRY_TOKEN_GHCR_IO`. The token must be one that registry accepts for writing to the module's repository. The registry's own documentation says how to get one. Without it, publish refuses before it sends anything.
- A module named under `@lf/` goes to the address `@lf/` maps to. When `LF_REGISTRY_BASE` is set, it goes under that address instead. It goes to no other address. Set `LF_REGISTRY_BASE` to publish to a mirror.
- Any other name has no mapped address. Give one with `--to <registry>/<path>`.
- With its token, publish checks that the version is not already in the registry. It refuses if it is: raise `version` in `package.json`. Two publishes of one version at the same moment can both pass this check.
- Publish puts the version's tag last. A publish that stops earlier leaves no version for `add` to find, and publishing again finishes it.

Publish starts the module once, with no network, to read the adapter protocol and the adapter type it states. It refuses before it sends anything when:

- the version is not a semantic version, or cannot be a registry tag;
- the module file is missing, is outside the module's folder, is reached through a link, or is over 64 MiB;
- `repository` in `package.json` is an `https` address that holds a user name or password;
- the adapter type the module states is not the name programs connect it by (the name rule above);
- the module does not start, or does not answer its manifest call within 30 seconds.

A `repository` that is not an `https` address with a host, or that has a query or a fragment, is not refused. The entry then has no source link.

The file formats are in [the contract](contracts/module-lock.md). To load the installed modules in your own Node program, see [the embedding guide](embedding.md#modules-from-a-registry).

### Plugins

A plugin adds functions a program can call. `@lf/pdf` turns text into a PDF file and needs no credential. `listen-fire connect @lf/pdf` installs it:

```
# externals/pdf/lf-external.yaml
name: pdf
kind: plugin
module: "@lf/pdf"
```

A program then imports it:

```
import { `@lf/pdf` as pdf } from plugins

crm = connect #acme_crm using acme

listen to crm-[c:Company]-> fire report {
  write crm-[:Company]-> { Name: c.Name, Report: pdf.render("Report for ${c.Name}") }
}
```

`pdf.render(text, { pageSize: "a4" | "letter", margin })` returns a file, A4 with 30 points of margin unless you say otherwise. It draws text in Helvetica, so a character outside Latin-1 (Chinese, an emoji) prints as `?`, and the run gets a warning naming `@lf/pdf`.

### How modules run

A module runs on your machine with your permissions: it can read and write what you can. Install only modules you trust.

- listen-fire starts a module when a run or a check needs it, and stops it after `moduleIdleTimeout` seconds unused (in `lf.yaml`, default 300).
- One call to a module may take `callTimeout` seconds (default 600).
- The `@lf/*` modules share one Node process, and so does any module whose `lf-external.yaml` says `trusted: true`. Every other module gets a process of its own.
- `runtime: node 24` in `lf-external.yaml` says what the module runs on. `listen-fire check` tells you if this machine lacks it or has an older version.
- In a module's `env:` values, `{lf}` is replaced with the module's own folder, `.lf/externals/<name>/`, for its state and logs.

## 4. Add a credential

```
listen-fire credential add --module <module> my_credential
```

This signs you in at the provider, or asks for the module's fields, and saves the result in `.lf/secrets.yaml`. A program uses the credential by name after `using`: `crm = connect #acme_crm using my_credential`. `listen-fire credential list`, `update` and `delete` manage the rest.

In containers and CI, set `LF_SECRET__<NAME>__<FIELD>` environment variables instead of keeping a file.

If other users can read your secrets file, listen-fire refuses it and tells you to run `chmod 600 <path>`.

## 5. Run

```
listen-fire run hello                                   # start `hello` by hand
listen-fire run hello --text "Acme Robotics"            # …with text, which the program reads as `run.Text`
listen-fire run hello --dry-run                         # show what it would write, and write nothing
listen-fire run --event events/company_created.json     # send a recorded event to every listen it matches
listen-fire run --poll summarise                        # poll now, for each listen that fires `summarise`
listen-fire runs                                        # your runs, most recent first
listen-fire runs show <run-id>                          # one run: its event, writes, output and attempts
listen-fire resume [<run-id>]                           # continue a waiting run now, or every run that is due
listen-fire runs rerun <run-id> [--force]               # run a failed run again
```

The event file is in `examples/lf-acme`.

What a program returns is its run's output, as with a cron job. `listen-fire run` and `listen-fire resume` print it when the run completes, as in section 1, and `listen-fire runs show` shows it for any run. A run started by a webhook, a schedule or a poll sends its value nowhere: it stays in the run's history. The history keeps up to 64 KiB of it, and keeps a returned file as a link to the file.

When a run fails, fix the program and run `listen-fire runs rerun <run-id>`. The rerun is the run's next attempt: it starts from the beginning, on the same event or text, with the program as it is now.

- A run that succeeded is refused: `run <id> succeeded on attempt 2; nothing to rerun`.
- If the failed attempt already wrote something, such as an email or a new record, a rerun would write it again. listen-fire lists those writes and stops. `--force` reruns it anyway.
- If the failed attempt failed on a write that may have been applied, a rerun may make that write again. listen-fire says so and stops. `--force` reruns it anyway.

## 6. Serve

```
listen-fire serve [--port N]
```

`listen-fire serve` runs your programs on their own. It receives webhooks, runs schedules, polls systems that have no webhooks, and runs any work that is due.

- It starts only once `listen-fire check` passes. Otherwise it prints each error and stops. `listen-fire drain`, `listen-fire run --webhook` and `listen-fire resume` with no run id do the same.
- An edit to a program takes effect within about a second. If the edit has an error, listen-fire prints it once and keeps running the programs it had.
- Set `publicUrl` in `lf.yaml` when the outside world reaches your machine at another address.
- `listen-fire cancel <run-id>` stops a run that is running or waiting.
- With `LF_LOG=debug`, listen-fire also says why something ran nothing when nothing went wrong, such as a record your listen's `WHERE` didn't match.

### Systems with no webhooks

- Each one is polled as often as its module says (Granola, every 5 minutes). To change that for one connection, set `pollEvery: { <credential>: 5m }` in `lf.yaml`.
- Listens on the same connection, edge and `WHERE` share one poll.
- The first poll only marks where to start, so the records already there start no runs.
- Each poll asks only for what is new since the last one. A record that already started a run doesn't start another.

### Listens that filter an earlier step

```
listen to f-[b:Boards WHERE b.Name == "Ops"]->-[n:Notes]-> fire a
```

This runs on new notes in the boards named Ops. listen-fire lists the matching boards when it starts serving the listen. It lists them again as often as the module asks, or every `resolveEvery: { <credential>: <duration> }` in `lf.yaml`.

- If the filter matches more than `listenScopeLimit` records (in `lf.yaml`, default 500), the listen is suspended, and listen-fire names it.
- `listen-fire listens` shows each such listen: what it watches, when it last listed it, and whether it is ok.

### Webhooks

For Attio, Affinity and Airtable, `listen-fire serve` registers a webhook at the provider as it starts, using the credential the connection names. Its address is under `<publicUrl>/api/public/webhook-sync/`. It is kept across restarts, and changed or removed as you edit your programs. If registering fails, listen-fire prints the error and tries again later.

Other senders post to a URL you give them: Stripe, a form service or your own app, through `@lf/webhook`. `listen-fire serve` prints each connection's URL as it starts: `<publicUrl>/hooks/<folder>/<credential>`, where `<folder>` is the module's folder in `externals/`. Each delivery's signature is checked, and so is its body, against the record type your listen states (`listen to stripe-[:Requests]-><Payment>`). A delivery that doesn't fit gets a 400 naming the fields, and runs nothing.

### Runs that start more runs

A run's writes can start more runs. A program that syncs two systems hears its own write come back, and two programs can feed each other.

- A change to a record within `loopWindow` of a run writing it (in `lf.yaml`, default `20s`) continues that run's chain. `listen-fire runs show` lists a run's `chain`.
- When a chain would grow past `loopDepth` runs (default 10), the listen that would add to it is paused with `LISTEN_LOOP`, naming the runs in the chain. Its new records are counted but not run (`listen-fire listens` shows the count) until you run `listen-fire listens resume <file>:<function>`.
- A `fire Name(…)` statement starts a new run of a function without waiting for it, in the chain of the run that fired it. A worker starts each fired run. At most `fireLimit` fired runs (in `lf.yaml`, default 10000) may be running or parked at once. A `fire` past that fails its run with `MOVENG_FIRE_CAP`.
- A write that would change nothing is not sent, so a sync's echo writes nothing and the chain ends. This works for Affinity, Airtable, Attio, Dealroom, Evertrace, Gmail and Google Sheets. For a listen on any other module, `listen-fire listens` says the echo runs again.

### Cloud compute that scales to zero

`listen-fire serve --doors-only` (or `LF_DOORS_ONLY=1`) answers webhooks by queuing them, so it suits compute billed by the request. It answers 202 and runs nothing itself. `listen-fire drain` workers run the queued work. Start them on a schedule, or with the [wake module](core-slots.md#the-wake).

- `listen-fire drain --until-idle` does the work that is due, then exits. A tick or poll missed while nothing was running happens once, on the next drain. Two workers never poll the same listen at once.
- `listen-fire drain --kinds poll_edge` claims only the kinds of work you name, so polls and run steps can have separate workers. The kinds are `resume_timer`, `wake_await`, `fire_event`, `poll_edge`, `resolve_listen`, `refresh_subscription`, `settle_race`, `judge_waiting` and `fired_run`. A schedule's ticks are `poll_edge` work.

### Deliveries

listen-fire keeps a receipt of each delivery, from a webhook or a poll: the events it brought, and the request it came in. The request is kept without its signature, its credential fields or the headers its module doesn't read.

- `listen-fire deliveries` lists them, most recent first (`--subscription <id>`, `--since <instant | 6h | 2d>`, `--json`).
- `listen-fire deliveries show <id>` prints one, with its events and the runs they started. Add `--request` to print the request, which may hold personal data.
- `listen-fire runs show` names the delivery a run came from.

If a provider sends a delivery id, a repeat delivery gets a 200 with `duplicate: true` and runs nothing. For a module you added yourself, name the header in its `lf-external.yaml`: `webhook: { deliveryIdHeader: x-github-delivery }`.

Sometimes a listen can't judge a new record, because its filter reads a field the module couldn't fetch (for example, when Slack's `conversations.info` fails). That listen runs nothing, and `@lf/system` reports `Arrival Not Judged`, naming the listen and the delivery. Once the provider answers again, put the delivery through that listen:

```
listen-fire listens replay <file>:<function> --delivery <id>
```

`--event <the event's Event Id>` works in place of `--delivery`. The kept request is read again, without checking its signature a second time, and only that listen runs. A listen that already ran the record runs nothing unless you add `--force`. If it still can't judge the record, it is reported again and the command exits 1.

The drain forgets a delivery older than `deliveries: { retainDays: 14 }` in `lf.yaml`, unless one of its runs is still running or waiting, or one of its events is still queued. It forgets the request at that age in any case. The runs stay, but a forgotten delivery can't be replayed.

With `--ephemeral`, a command's runs and receipts are gone when it exits.

## 7. Upgrade a project

`engine:` in `lf.yaml` is the language version your programs are written for, such as `0.16.0`. listen-fire runs any project pinned to its own minor version: listen-fire 0.16.5 runs `0.16.x`. It refuses a newer pin, telling you to upgrade listen-fire, and an older one, telling you to run `listen-fire upgrade`.

`listen-fire upgrade --check` prints what would change. `listen-fire upgrade` rewrites your programs in the current language and moves `engine:` to it.
