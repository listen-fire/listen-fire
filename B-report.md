# Stream B report: step recording (PLAN-2, Tasks 1–8)

## Status

Done. All eight tasks landed, one commit per task (plus the wasm rebuild commit the plan names). Not pushed; the ship gate was not run.

## Worktree and branch

- Worktree: `/Users/henrystanford/src/listen-fire/.claude/worktrees/agent-a66fd4c8a84e82cf4`
- Branch: `worktree-agent-a66fd4c8a84e82cf4`, based on local `main` at `7bfca8caa3` (not behind).

## Commits

1. `f8a1faa172` feat(engine): the trace places each step at its file, line and address
2. `5c8e5383c6` feat(engine): assignments and calls on the trace, with capped values
3. `405d7cb411` feat(engine): a walk records its first iterations, a gate what it read
4. `0e3af4eab8` feat(engine): each write's outcome and modes, and where a run failed
5. `86e4399f31` feat(engine): a run's recorded values stop at its budget, across parks
6. `c8be2dfd11` build(wasm): artifacts rebuilt for step recording
7. `042cf6d47e` feat(engine): the recording option and the run-trace contract for hosts
8. `e051a1a8bc` feat(lf): run --record, and runs show places each step
9. `460035dd81` docs: step recording in the trace, its option and its contract

## Verification

- `cargo test -p listen-fire-parser --lib statement_span`: 1 passed.
- `cargo test -p listen-fire-engine` (after Task 5): 309 lib tests passed, every integration test passed. This includes the values-off leak test (`below_the_values_level_no_event_or_record_data_reaches_the_trace`: four programs at `none`, `places` and `values`; no sentinel below `values`, each program's own sentinels at `values`).
- `bash scripts/build-movement-wasm.sh`: `movement.wasm` changed (sha256 `8c62645e…`). `movement_parser.wasm` was byte-identical, because the parser's new method is not linked into it.
- `pnpm --filter @listen-fire/engine test -- --maxWorkers=2`: 56 suites, 800 tests passed.
- `pnpm --filter @listen-fire/engine-contracts test -- --maxWorkers=2`: 492 passed. The `contract_docs` subset: 24 passed.
- Type-checks were clean for `@listen-fire/engine`, `@listen-fire/engine-contracts` and `lf-cli`.
- `cargo test -p listen-fire`: 574 lib tests and all integration tests passed. The `run_show::` tests are 7, the 2 new ones included, and the existing expected text is unchanged.
- The CLI tests ran with `LF_BIN=/Users/henrystanford/src/listen-fire/target/debug/lf-B` over `example_project`, `imported_fire` and `step_recording`: 20 of 20 passed.
- `pnpm docs:build`: 75 pages, no broken links.
- A hand-run with `lf-B` against a copy of `examples/lf-acme` and the step_recording fixture: `run --event … --record values`, then `resume`, then `runs show`. Output (abridged):

  ```
  lib/welcome:6  call greeting(word: "Welcome", name: "Vireo Robotics")
  lib/greeting:2  statement
  lib/welcome:6  set line = "Welcome Vireo Robotics"
  lib/welcome:7  if: true (line = "Welcome Vireo Robotics")
  lib/welcome:8  write landed {"Name":"Welcome Vireo Robotics"}
  recording: values
  lib/welcome:11  write landed {"Name":"Follow up Vireo Robotics"}
  ```

## Deviations

1. **The failure test's program is rewritten.** The plan's program used the retired `ERROR(…)` and read `monster` inside `f`, where it is not in scope. The test uses `fail("no plan for ${name}")` with `name` as a parameter. The expected entry is unchanged.
2. **Text caps count UTF-16 units.** The plan and its surrogate-pair test both say so. The engine's own `.length` counts code points.
3. **`block.recorded` is emitted at `places` as well as `values`.** Its Decision says so. The global constraint says today's kinds gain members only at `values`.
4. **`write.modes` lists only the fields written with a mode** (`Title?:`, the append forms). A plain field is left out. `modes` is absent when no field has a mode, which Task 7's `write landed` lines need.
5. **Only the cost-cap warning keeps its message below `values`.** The engine emits no warning for a deprecated language version.
6. **Two documentation updates moved from Task 8 into the Task 6 commit:**
   - the engine README's list of segment-input members (`recording?`);
   - the park-state document's shape (`recordedValueBytes?`).

   The contract-document tests fail without them. The prose landed in Task 8.
7. **The usage text in `crates/lf/src/main.rs` landed in the Task 7 commit,** not Task 8's.
8. **Tests and code were written together in Tasks 2–5,** not test first. The leak test and the parallel-arms test passed on their first run; the plan allowed that.
9. **A gate whose condition reads no data still records an empty `reads` (`{}`) at `values`.**
10. **The shared `target/debug/listen-fire` was rebuilt by my builds.** It is the same source as `lf-B`.

## Questions

1. **A `sleep` prints as `if: false` in `runs show`.** The engine traces a parked sleep as a gate with outcome false, which is today's behaviour and unchanged. With a place it reads oddly in `runs show` (for example `lib/welcome:10  if: false`). Recommendation: leave it for this change, and give a parked sleep its own wording in a later pass.
2. **Write provenance does not gain its file.** DESIGN Piece 4 says write provenance "gains the file too"; PLAN-2 has no task for it, and I did not build it. Recommendation: confirm it belongs to stream C's plan, or add a small task here.
3. **A resumed segment's re-entered statement has no `statement` entry.** Its entries are placed. A debugger sees the resume through the segment's opening `recording` entry. Recommendation: accept this.

## Report path

`/Users/henrystanford/src/listen-fire/.claude/worktrees/agent-a66fd4c8a84e82cf4/B-report.md`

## Fix-up round (2026-12-01)

Two fixes on top of the nine commits.

1. **A recorded park is a wait.** From `places` on, the four places the engine parks (sleep, await, until, the cost cap) trace a new `parked` entry, placed at the waiting statement, instead of `gate` with outcome false. With no recording option and at `none`, the `gate` stays. `runs show` prints `waits here (the run parks)`. This answers Question 1.
2. **Write provenance names its file.** From `places` on, a `literal` origin carries `file` (the `sha256:` name a place uses) beside `span`. Absent option, and `none`: the origin is as it was. This answers Question 2.

Commits: the source, docs and tests in one; the wasm rebuild in its own.

Verification:
- `cargo test -p listen-fire-engine`: 311 lib tests passed (two new: `a_park_is_recorded_as_a_wait_and_not_as_a_false_condition`, `a_literal_set_in_a_library_names_that_library_s_file_in_the_write_s_provenance`), every integration test passed.
- `cargo test -p listen-fire`: 575 lib tests passed (one new, in `run_show`), every integration test passed.
- `pnpm --filter @listen-fire/engine test -- --maxWorkers=2`: 800 passed. `engine-contracts`: 492 passed. Type-checks of both: clean.
- CLI tests with `LF_BIN=…/target/debug/lf-B` (rebuilt from this source) over `step_recording`, `imported_fire`, `example_project`: 20 of 20 passed. `step_recording` now asserts a `waits here` line between the two writes and no `if: false`.

Deviations:
- Provenance `file` appears from `places`, not at `none`: `none` emits no `recording` entry, so a hash there could not be read against a file list.
- `parked` also covers the cost cap's pause and `await until`, since they share the park.

## Write index follow-up (2026-12-01)

Controller ruling on stream C's question 3: a `write` trace entry names its stored record.

- `write` carries `writeIndex` from `places` up: its record's position in the segment's `writes` (the number provenance cites). Absent for a write that stored no record (a failed one), and with no recording option or at `none`.
- Index space is the segment's: a resumed segment's `writes` start again at 0, so does the index (pinned in the engine test and through the CLI, which shows 0 for the write before the park and 0 for the one after).
- Concurrent flows: the index is renumbered into program order as entries are handed over (all joined flows' writes are final by then), matching the result's list. Not covered by a dedicated test.
- Commits: source, docs, tests, CHANGELOG; the wasm rebuild in its own.
- Verification: `cargo test -p listen-fire-engine` 313 lib passed; `cargo test -p listen-fire` 575 lib passed, integration passed; engine package 800 passed, type-check clean; engine-contracts 492 passed; `step_recording` CLI test with `lf-B`: 5 of 5.
- Deviation: the existing places pin `a_write_is_traced_...` gained `"writeIndex": 0` (a pin at `places`, not at no option). The write test with a failing write uses a Failed outcome (no writes list on a failed run), so it checks the failed entry's absent index and the landed one's 0; the two landed writes are matched to stored externalIds in a separate run.
