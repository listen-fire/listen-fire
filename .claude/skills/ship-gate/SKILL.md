---
name: ship-gate
description: Run the batched shippability gate — the workspace typecheck, the cargo tests, the package test sets, the wasm rebuild check, the docs build and the boundary scripts in parallel — and drive fix-up dispatch on failure. Use before pushing or releasing; never during iteration.
---

# Ship gate

The only place expensive verification runs (see CLAUDE.md "Done vs shippable").
Gates everything accumulated on local main since the last gate.

## Procedure

0. First, one after the other, build the two WebAssembly modules the
   `listen-fire` crate's tests and the `lf-cli` end to end tests load:
   `corepack pnpm --filter @listen-fire/airtable build:component` (gives
   `modules/airtable/dist/airtable.wasm`), then
   `corepack pnpm --filter @listen-fire/pipedrive build:component` (gives
   `test-modules/pipedrive/dist/pipedrive.wasm`). CI builds them too. Locally
   nothing builds them before the gate, so the gate builds them first.
1. Then, alone: `scripts/build-test-fixtures.sh`. It deletes every built test
   fixture and builds it again from source (the three under `test-modules`
   among them, so pipedrive is built twice; Airtable is a module, not a
   fixture, and only step 0 builds it). The tests read whatever built file
   lies on disk and never check it against its source, so a stale one passes
   (the 0.18.0 gate ran its limiter tests on a probe whose source no longer
   built; caught 2026-12-22). A failure here is a gate failure.
2. Then run these in parallel, in the background (independent processes):
   - Typecheck: `NODE_OPTIONS=--max-old-space-size=8192 pnpm -r code:type-check`.
     NEVER `pnpm -r tsc --noEmit` — no package defines a `tsc` script, so it
     matches nothing and exits 0 having checked NOTHING (caught 2026-08-02).
   - The test sets, each through its own `pnpm --filter <package> test`
     (jest and ts-jest are the root install's): `@listen-fire/movement-lang`,
     `@listen-fire/engine`, `@listen-fire/engine-contracts`,
     `@listen-fire/handbook`, `@listen-fire/module-kit`,
     `@listen-fire/fake-channels`, `lf-cli`, and the modules the chunk touched
     (gmail, slack and affinity at least; CI runs those three).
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

- Never run the gate mid-iteration; batch per shippable chunk.
- Legs run as background tasks — don't block on one before starting the other.
- Report results plainly: what ran, what passed, what failed with verbatim
  output. No hedging.
- In a worktree, run the `lf-cli` legs with `LF_MODULES_DIR=<worktree>/modules`
  and `LF_SERVE_MODULE=<worktree>/apps/cli/node_modules/.bin/serve-module`:
  a binary under the shared target walks up to the main checkout, so it would
  otherwise load the main checkout's modules and serve them with its module-kit.
