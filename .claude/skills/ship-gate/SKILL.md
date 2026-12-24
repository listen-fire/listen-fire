---
name: ship-gate
description: Run the batched shippability gate — the workspace typecheck, the cargo tests, the package test sets, the wasm rebuild check, the docs build and the boundary scripts in parallel — and drive fix-up dispatch on failure. Use before pushing or releasing; never during iteration.
---

# Ship gate

The only place expensive verification runs (see CLAUDE.md "Done vs shippable").
Gates everything accumulated on local main since the last gate.

## Procedure

1. First, alone: `scripts/build-test-fixtures.sh` (about a minute). It deletes
   and builds again, from source, every built file the tests read: the
   component of every package under `modules/`, `role-modules/` and
   `test-modules/` that has a `build:component` script, and every test fixture
   with a `build.mjs`. The tests read whatever built file lies on disk and
   never check it against its source, so a stale one passes and a missing one
   fails for no fault of the code. Both have happened: the 0.18.0 gate ran its
   limiter tests on a probe whose source no longer built, and a later gate
   failed 85 tool tests because seven module components had never been built
   (2026-12-22 and 2026-12-23). A failure here is a gate failure.
2. Then run these in parallel, in the background (independent processes):
   - Typecheck: `NODE_OPTIONS=--max-old-space-size=8192 pnpm -r code:type-check`.
     NEVER `pnpm -r tsc --noEmit` — no package defines a `tsc` script, so it
     matches nothing and exits 0 having checked NOTHING (caught 2026-08-02).
   - The test sets, each through its own `pnpm --filter <package> test`
     (jest and ts-jest are the root install's): `@listen-fire/movement-lang`,
     `@listen-fire/engine`, `@listen-fire/engine-contracts`,
     `@listen-fire/handbook`, `@listen-fire/module-kit`,
     `@listen-fire/fake-channels`, `lf-cli`, and the modules the chunk touched
     (gmail, slack, system and affinity at least; CI runs those four), and
     `@listen-fire/web`, which no CI job runs and whose dependencies the audit
     fix of 2026-12-23 changed.
   - The peer floors: `node scripts/release/check-peer-floors.mjs`. It checks
     every package's shipped programs (the handbook's chapters, each module's
     handbook section) with the checker of the oldest core its peer range
     admits, which it installs from npm into `node_modules/.cache/peer-floors`
     (needs the network the first time; why it is not in the unit tests). A
     failure names the package and the program: raise that package's core peer
     floor in its own changeset.
   - The Postgres leg: `pnpm --filter lf-cli test:postgres` with
     `LF_TEST_POSTGRES_URL` pointing at a throwaway `postgres:16` container
     you start for the gate and remove after it. The address ends
     `?sslmode=disable`: the container has no TLS, and an address without that
     mode requires it.
   - `cargo test --locked --workspace` (the crates' own suites and corpora).
   - `cargo test --locked --manifest-path crates/movement-checker/Cargo.toml --features key-sweep`
     (the sweep is off by default; with it on, a message or offered edit that
     prints a type's key instead of the name it shows fails).
   - The wasm rebuild check: `./scripts/build-movement-wasm.sh`, then
     `git status --short packages/movement-lang/wasm` must be empty (the
     `rebuild-matches-committed` job in movement-wasm.yml).
   - `pnpm docs:build`.
   - `node scripts/check-engine-boundary.cjs`,
     `node scripts/check-module-boundary.cjs` and
     `node scripts/check-email-shared.cjs`: all exit 0 (CI runs all three).
   - The cli-only build CI runs, after the cargo tests (one cargo build at a
     time): `cargo build --locked -p listen-fire --no-default-features --features cli`.
     The default build does not prove it: code behind a feature can fail to
     compile only without that feature.
   - Three more that CI runs: `node scripts/release/sync-core-version.mjs --check`,
     `corepack pnpm audit --prod --audit-level high`, and the other legs of
     `movement-wasm.yml` (read the file for their commands; they change).
   - The export scripts' tests: `node --test scripts/module-export/move-module.test.mjs < /dev/null`
     (the whole set; it holds the copies of the Rust limiter equal to their
     originals and its toolchain pin equal to the repository's).
3. **Green** → report gate-passed; push only if the user has asked for a push,
   and only on the exact commit the gate passed.
4. **Red** → dispatch a fix-up agent (the `implementer` agent) carrying ONLY:
   the verbatim failure output, the suspect files, and the constraint "fix the
   gate failure, change nothing else". Re-run the failed leg (scoped to the
   failing files first, then the full leg).
5. Two failed fix-up rounds → stop and escalate to the user with the evidence.

## Rules

- A worker limit goes to a package's test script as `pnpm --filter <package> run test --maxWorkers=2`.
  Written after a bare `test` it is refused by pnpm and the set does not run at all.
- The tool's own test set (`lf-cli`) leaves about 2,700 folders and 5 GB in the
  system temp folder on every run, and takes about 24 minutes. Note the time
  before it starts, and when it ends remove the `lf*-*` folders in `$TMPDIR`
  made since then, in the same step: a cleanup step of its own sits behind the
  free disk check and never runs (both happened, 2026-12-23). Remove nothing
  older and nothing with another name; other projects keep folders there.
- Give every leg a time limit. A test file that leaks a listening server never
  exits, and the leg then waits for ever (the tool's set did, 2026-12-23).

- Never run the gate mid-iteration; batch per shippable chunk.
- Legs run as background tasks — don't block on one before starting the other.
- Report results plainly: what ran, what passed, what failed with verbatim
  output. No hedging.
- In a worktree, run the `lf-cli` legs with `LF_MODULES_DIR=<worktree>/modules`
  and `LF_SERVE_MODULE=<worktree>/apps/cli/node_modules/.bin/serve-module`:
  a binary under the shared target walks up to the main checkout, so it would
  otherwise load the main checkout's modules and serve them with its module-kit.
