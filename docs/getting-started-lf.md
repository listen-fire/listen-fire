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
- `externals/`, where a module of your own is kept (a module you `add` is kept in `lf-modules/`);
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

Some systems send no webhooks: Granola, Evertrace, Dealroom and GitHub's notifications. listen-fire polls them, asking for new records on a timer, and you listen to them the same way: `listen to granola-[n:Meetings WHERE List.includes(n.Folders, "deals")]-> fire summarise`.

Run `listen-fire check` after every edit. It lists each mistake with its file and line. Fix them before you run.

## 3. Connect a system

Each system you connect is a module: a small separate program that listen-fire starts for you. A module you `add` from the list is pinned in `lf.lock`, and `listen-fire connect` stores its install in your secrets file, `.lf/secrets.yaml`; no folder is written in `externals/`. A module of your own is a folder in `externals/` holding an `lf-external.yaml` that says how to start it or where to reach it, and `connect` writes that folder when you give it a path or a server URL.

```
listen-fire add <module>             # fetch a module into the project and pin it (see Modules from a registry, below)
listen-fire modules                  # the modules this project has
listen-fire modules show <module>    # what a program can read, write and listen to through one module
listen-fire connect <module>         # answer its setup questions and store its install
listen-fire modules test <folder>    # for a module's author: run it against its fake, with the vendor's answers broken one way at a time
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

Without `--yes`, `connect` asks only for what a module has no default for. A setting the module declares optional is left at its default and is not asked about, except an optional secret: at a terminal `connect` asks for it with hidden input (return skips it), and under `--yes` or with no terminal it does not ask and does not require it (`--setting <name>=<value>` gives it, which leaves the value in your shell's history). `connect` ends with one line saying how many settings it left and the command that changes one. To change a setting later, connect again with the flag: `listen-fire connect <module> --yes --setting <name>=<value>` keeps every key and secret already stored, and `--setting <name>=` puts the setting back to its default. `modules show <module>` lists a module's settings with the default each label names.

`extract(…)` and `extractOne(…)` call AI models. `listen-fire add models=@lf/anthropic`, then `listen-fire connect models=@lf/anthropic`, stores your Anthropic API key; name it in `lf.yaml` with `core: { models: "@lf/anthropic" }`.

To point a module at a fake or a proxy instead of the real provider, add `--base-url <url>`, and `--oauth-authorize-url` and `--oauth-token-url` for its sign in. [`examples/lf-attio`](../examples/lf-attio) walks through Attio end to end, against real Attio or a fake one.

### Modules from a registry

Every adapter, and every plugin except `web`, comes from the modules list: run `listen-fire add <name>` before `listen-fire connect <name>`. The list is the public repository [`listen-fire/modules`](https://github.com/listen-fire/modules), and `listen-fire modules show <name>` prints what a listed module is before you install it.

A module comes from a container registry. `listen-fire add` fetches it into the project and pins it. Give it a name, and it finds the registry address in the modules list. Give it a registry address, and it needs no list. `@0.14` takes the newest 0.14 release; with no version, `add` takes the newest release.

```
$ listen-fire add @lf/airtable@0.14
@lf/airtable 0.14.3, from ghcr.io/listen-fire/modules/airtable
@lf/airtable is in the modules list, published at ghcr.io/listen-fire/modules/airtable.
It runs inside listen-fire as a WebAssembly module.
It may send requests to: api.airtable.com
It may also send requests to an address you give at listen-fire connect --base-url.
Add it? [y/N]: y
added @lf/airtable 0.14.3 in lf-modules/@lf/airtable (lf.lock pins it)
next: listen-fire connect @lf/airtable
```

- The modules list is a repository of one small file for each module. Its file says where the module is published, which hosts it may send requests to, and each released version with the checksum of that release. Adding a module by name means typing `listen-fire add @scope/name`. `add` then takes only a version the file lists, installs it only when its checksum is the one the file records, and refuses a module that reaches a host the file does not list. `add` of an address reads no list, and says so.
- `add` shows what the module may reach before it fetches the file. On a terminal it asks first; `--yes` skips the question.
- Commit `lf.lock`. It records each module's version and checksum.
- Do not commit `lf-modules/`. It holds the files, and listen-fire lists it in `.gitignore` when it first writes a module there. If `.gitignore` is a link or cannot be read, listen-fire leaves it as it is and says so.
- `listen-fire install` makes `lf-modules/` match `lf.lock`. It fetches what is missing or altered, and removes a module folder the lock does not name.
- In CI or a Dockerfile, run `listen-fire install --frozen`. It never changes `lf.lock`. If a hand edit or a merge left the file needing a rewrite, it fails: run `listen-fire install` on your machine and commit the result.
- `listen-fire check` verifies `lf-modules/` against `lf.lock` without the network.
- `listen-fire update` moves each module to the newest version in its range. For a module added by name, that is the newest version the list holds. It does not take a version that may reach a new host: it names the version and exits 1, and `listen-fire add <module>@<version>` accepts it. `update --dry-run` shows what would change.
- `install`, `check` and `run` never read the list. If the list cannot be reached, or a module's file is removed from it, the project keeps running what `lf.lock` pins. Only `add` of that name and `update` of that module stop, and they say why.
- `lf.lock` marks a module added by name with `listed: true`. To take such a module from its address instead, run `listen-fire remove` on it first.
- `listen-fire remove <module>` takes a module out of `lf-modules/` and `lf.lock`.
- `web` is the one module that ships with listen-fire, and it needs no `add`.
- A module can need a newer listen-fire than yours. `add` refuses it before fetching the file, and says to upgrade listen-fire or add an earlier version.
- A private registry needs a token in `LF_REGISTRY_TOKEN_<HOST>`: the registry's host in upper case, with `.` written `_`, `-` written `__`, and the `:` before a port written `___`. For `ghcr.io` it is `LF_REGISTRY_TOKEN_GHCR_IO`.
- To read a copy of the list, such as your company's own, set `LF_MODULES_LIST` to its address wherever `add` or `update` run. It is an `https` address, or an `http` address on this machine.

#### Publishing a module

If a system you use has no module yet, you can write one and publish it, so that others can `add` it, and get it listed so that they can add it by name. [Writing a module](writing-a-module.md) shows how.

The file formats are in [the lock contract](contracts/module-lock.md) and [the modules list contract](contracts/modules-list.md). To load the installed modules in your own Node program, see [the embedding guide](embedding.md#modules-from-a-registry).

### Plugins

A plugin adds functions a program can call. `@lf/pdf` turns text into a PDF file and needs no credential. `listen-fire add @lf/pdf` fetches it and `listen-fire connect @lf/pdf` stores its install. A plugin of your own is a folder like this one:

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

`pdf.render(text)` returns a file, A4 with 30 points of margin unless you pass a second argument, `{ pageSize: "a4" | "letter", margin, name }`. It draws text in Helvetica, so a character outside Latin-1 (Chinese, an emoji) prints as `?`, and the run gets a warning naming `@lf/pdf`.

### How modules run

A module runs on your machine with your permissions: it can read and write what you can. Install only modules you trust.

- listen-fire starts a module when a run or a check needs it, and stops it after `moduleIdleTimeout` seconds unused (in `lf.yaml`, default 300).
- One call to a module may take `callTimeout` seconds (default 600). A module loaded as a WebAssembly file whose call passes it takes no new call on that copy, and its next call starts in a fresh copy, so what it kept in memory between calls is gone ([what every loaded module is held to](contracts/role-modules.md#what-every-loaded-module-is-held-to)).
- A run may make `maxRunRequests` requests to outside systems (in `lf.yaml`, default 10,000, kept across its waits), and one answer from a module may be `maxAnswerBytes` long (default 16777216). A run over the first fails with `RunRequestLimitExceeded` and a module's answer over the second with `ModuleAnswerTooLarge`. Both sit beside `maxRunCostUsd`, which bounds what a run spends ([run limits](contracts/run-limits.md)).
- A module shares one Node process with others when it comes from the release's own folder, or when its `lf-external.yaml` says `trusted: true`. Its name decides nothing. Every other module gets a process of its own.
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
- A credential that another command changes, with `listen-fire credential update` say, is not read again: a running `listen-fire serve` keeps the old value, its address and key included, until it is restarted.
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

Other senders post to a URL you give them: Stripe, a form service or your own app, through `@lf/webhook`. `listen-fire serve` prints each connection's URL as it starts: `<publicUrl>/hooks/<folder>/<credential>`, where `<folder>` is the module's folder in `externals/`. Each delivery's signature is checked, and so is its body, against the record type your listen states (`listen to stripe-[:Requests]-><Payment>`). A delivery that doesn't fit gets a 400 naming the fields, and runs nothing. A delivery's runs go on when the sender hangs up. At most 64 deliveries from this door run at once, and one more is queued and run by the server's queue.

### Stopping `serve`

SIGTERM or Ctrl-C starts a stop. A stop has one time budget, 25 seconds by default, so it ends before the 30 seconds many hosts give a process before they kill it.

- A new delivery is answered 503 once the stop has begun, so its sender delivers it again.
- The runs that `/hooks` deliveries started are waited for, up to 20 seconds of the budget. Then `serve` prints one line for each run still running, `run <id> was cut off by the stop: it had not ended 20s after listen-fire was asked to stop`.
- A second SIGTERM or Ctrl-C ends that wait at once. The lines for the runs still running are printed, and `serve` goes on to stop.
- Releases to a limiter module are then waited for, for what is left of the budget and at least 3 seconds. After that the externals `serve` started are stopped.

`LF_SERVE_STOP_WAIT_MS` sets the budget, in whole milliseconds. The wait for runs gets the budget less a reserve for the steps after it. The reserve is a fifth of the budget, and at most 5 seconds. A value that is not a whole number of milliseconds, a negative one included, stops `serve` before it starts, and says so. Zero waits for no runs.

### Runs that start more runs

A run's writes can start more runs. A program that syncs two systems hears its own write come back, and two programs can feed each other.

- A change to a record within `loopWindow` of a run writing it (in `lf.yaml`, default `20s`) continues that run's chain. `listen-fire runs show` lists a run's `chain`.
- When a chain would grow past `loopDepth` runs (default 10), the listen that would add to it is paused with `LISTEN_LOOP`, naming the runs in the chain. Its new records are counted but not run (`listen-fire listens` shows the count) until you run `listen-fire listens resume <file>:<function>`.
- A `fire Name(…)` statement starts a new run of a function without waiting for it, in the chain of the run that fired it. A worker starts each fired run. At most `fireLimit` fired runs (in `lf.yaml`, default 10000) may be running or parked at once. A `fire` past that fails its run with `MOVENG_FIRE_CAP`.
- A write that would change nothing is not sent, so a sync's echo writes nothing and the chain ends. This works for Affinity, Airtable, Attio, Dealroom, Evertrace, Gmail and the spreadsheets of Google Drive. For a listen on any other module, `listen-fire listens` says the echo runs again.

### Cloud compute that scales to zero

`listen-fire serve --doors-only` (or `LF_DOORS_ONLY=1`) answers webhooks by queuing them, so it suits compute billed by the request. It answers 202 and runs nothing itself. `listen-fire drain` workers run the queued work. Start them on a schedule, or with the [wake module](core-slots.md#the-wake).

- `listen-fire drain --until-idle` does the work that is due, then exits. A tick or poll missed while nothing was running happens once, on the next drain. Two workers never poll the same listen at once.
- `listen-fire drain --kinds poll_edge` claims only the kinds of work you name, so polls and run steps can have separate workers. The kinds are `resume_timer`, `wake_await`, `fire_event`, `poll_edge`, `resolve_listen`, `refresh_subscription`, `settle_race`, `judge_waiting` and `fired_run`. A schedule's ticks are `poll_edge` work.

### Deliveries

listen-fire keeps a receipt of each delivery, from a webhook or a poll: the events it brought, and the request it came in. The request is kept without its signature, its credential fields or the headers its module doesn't read.

- `listen-fire deliveries` lists them, most recent first (`--subscription <id>`, `--since <instant | 6h | 2d>`, `--json`).
- `listen-fire deliveries show <id>` prints one, with its events and the runs they started. Add `--request` to print the request, which may hold personal data.
- `listen-fire runs show` names the delivery a run came from.

If a provider sends a delivery id, a repeat delivery is answered 202, as the first was, with `duplicate: true` and no runs, and runs nothing. For a module you added yourself, name the header in its `lf-external.yaml`: `webhook: { deliveryIdHeader: x-github-delivery }`.

Sometimes a listen can't judge a new record, because its filter reads a field the module couldn't fetch (for example, when Slack's `conversations.info` fails). That listen runs nothing, and the unit `system` reports `Arrival Not Judged`, naming the listen and the delivery. Once the provider answers again, put the delivery through that listen:

```
listen-fire listens replay <file>:<function> --delivery <id>
```

`--event <the event's Event Id>` works in place of `--delivery`. The kept request is read again, without checking its signature a second time, and only that listen runs. A listen that already ran the record runs nothing unless you add `--force`. If it still can't judge the record, it is reported again and the command exits 1.

The drain forgets a delivery older than `deliveries: { retainDays: 14 }` in `lf.yaml`, unless one of its runs is still running or waiting, or one of its events is still queued. It forgets the request at that age in any case. The runs stay, but a forgotten delivery can't be replayed.

With `--ephemeral`, a command's runs and receipts are gone when it exits.

## 7. Upgrade a project

`engine:` in `lf.yaml` is the language version your programs are written for, such as `0.18.0`. listen-fire runs any project pinned to its own minor version: listen-fire 0.18.0 runs `0.18.x`. It refuses a newer pin, telling you to upgrade listen-fire, and an older one, telling you to run `listen-fire upgrade`.

`listen-fire upgrade --check` prints what would change. `listen-fire upgrade` rewrites your programs in the current language and moves `engine:` to it.
