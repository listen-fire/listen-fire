# Documentation

The handbook teaches the language itself: [`packages/handbook`](../packages/handbook), with its chapters under [`chapters`](../packages/handbook/chapters). These guides cover running your programs.

- [`getting-started-lf.md`](getting-started-lf.md): make a project folder, write a program, connect a system and run it with the `listen-fire` command.
- [`core-slots.md`](core-slots.md): keep your runs in Postgres, use another AI vendor, keep files in a bucket, and the other choices under `core:` in `lf.yaml`.
- [`lf-json.md`](lf-json.md): the JSON each `listen-fire` command prints under `--json`, for an agent that drives it.
- [`writing-a-module.md`](writing-a-module.md): write a module for a system listen-fire has no module for, test it and publish it.
- [`embedding.md`](embedding.md): run the engine inside your own product.
- [`embedding-fragments.md`](embedding-fragments.md): check and run a piece of listen-fire written inside a file of your own language, from Rust.
- [`editor-zed.md`](editor-zed.md): highlighting, errors and completion for `.mvt` files in the Zed editor.
- [`contracts/`](contracts/README.md): the versioned formats and protocols between the engine, the code that runs it and the modules, such as the adapter protocol a module serves, with the versions each release supports and deprecates.

## Upgrading a project

- [`language/migrating-to-0.18.md`](language/migrating-to-0.18.md): move a project from 0.17 to 0.18, where email is one module per provider, Google Sheets is part of the Google Drive module, `@lf/forms` and Telegram's linked identities are removed, the built in parts are named for their role, Affinity asks no model, the Anthropic client and the Postgres limiter are modules you add, the host's own events are the unit `system`, Postgres addresses require TLS, a run counts requests, files and the modules' reads and writes change as its sections say, and every adapter is installed with `listen-fire add`.
- [`language/migrating-to-0.17.md`](language/migrating-to-0.17.md): move a project from 0.16 to 0.17, where the standard library is named per type, `ai(…)` is removed, an edge says how many records it holds, and a list is never one value.
- [`language/migrating-to-0.16.md`](language/migrating-to-0.16.md): move a project from 0.15 to 0.16, where `Actor` and `@user_*`/`@actor_*` are retired and Slack's `drop_own_messages` becomes `` NOT m.`Sent By This App` ``.
- [`language/migrating-to-0.15.md`](language/migrating-to-0.15.md): move a project from 0.14 to 0.15, where `coalesce` is typed as `a ?? b` and Airtable and Google Sheets cells that can be empty are `T | null`.
- [`language/migrating-to-0.14.md`](language/migrating-to-0.14.md): move a project from 0.13 to 0.14, where a field read through a value that may be missing is written `?.` and `lazy` is a closure.
- [`language/migrating-to-0.13.md`](language/migrating-to-0.13.md): move a project from 0.12 to 0.13, where buttons and forms replace callbacks and `await first(x)` is `await x`.
- [`language/migrating-to-0.12.md`](language/migrating-to-0.12.md): what changed for an automation written before 0.12, under the integer versions 1 to 4. `lf-platform` upgrades these.

## The platform, lf-platform

The hosted platform that runs programs for teams (its API, web app, admin app and dev loop) is a separate repository, `lf-platform`, in the same GitHub organisation. Its documentation lives there:

- `docs/dev-loop.md`: run the whole stack locally against real Postgres and Redis and fake outside services, drive the UI, send in test events, and see what the system did.
- `api-ingest.md`: send records in over HTTP with an API key.
- `security-google-oauth.md`: the security of the Google OAuth integration, set out against the CASA Tier 2 requirements.
- `engine-host.md`: how the platform runs the engine: spend metering, the write locks across runs, the production and test hosts, and what stays outside the contract.
- `deploy/`: self-hosting, starting with `SELF_HOSTING.md`, plus upgrade notes and guides for Render, AWS, Vercel and your own identity provider.

## The documentation site

`pnpm docs:build` builds a static site into `site/` (gitignored) from the handbook chapters and the guides and contracts above, then checks every internal link. The generator is [`scripts/docs/build.mjs`](../scripts/docs/build.mjs), and it needs no install. The [`docs` workflow](../.github/workflows/docs.yml) publishes the site to GitHub Pages on a `docs-v*` tag or a manual run, never on a branch push.

The language server links into the site, so its URLs stay stable:

- A URL is `/docs/<key>/<page>#<anchor>`. `<key>` is the release's compatibility key: `0.12` for every 0.12.x, and `1` from 1.0. A pre-release is published under `/docs/next/`. A link from before keys, `/docs/v5/<page>#<anchor>`, redirects to the same page and anchor under the key.
- `<page>` is a handbook chapter id (`foundations`, `anatomy`, `expressions`, `writes`, `traversal`, `extraction`, `branching`, `listeners`, `asks`, `patterns`, `use-cases`, `runs`, `reference`, `builtins`), a guide (`getting-started-lf`, `writing-a-module`, `core-slots`, `lf-json`, `embedding`, `adapter-protocol`, and `migrating-to-0.12` to `migrating-to-0.16`), `contracts`, or `contracts-<name>`.
- `<anchor>` is the heading's GitHub style slug. The handbook's `###` section names (`writes#identity`) are the same anchors the in-app handbook uses.
- Pages are files, so `.html` works too (`/docs/0.12/writes.html#identity`).
- A new compatibility key appears in the version selector from the Cargo version. Older keys stay at their URLs.
