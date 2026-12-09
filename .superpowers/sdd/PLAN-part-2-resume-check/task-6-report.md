# Task 6 report

Files: apps/cli/src/__test__/resume_check.test.ts; fixtures movements/resume_{passed,held,ahead,borrowed}/.
Method: each test copies the acme project, patches the acme_crm external so `Company` has a `Stage` enum read from `stages.json` at describe time, parks `lf run main` on `sleep(1s)`, rewrites stages.json, then `lf resume <id>`. Parked state edited via sqlite (`leaf.state`) with node:sqlite. A refused resume FAILS the run (state gone), so each "contrast" uses a second project.

Tests (all pass, `node --test` with LF_BIN etc., concurrency 1):
1. passed line: first write `Stage: "a"`, stages become [b,c]; `lf check` fails MOV_ENUM_UNKNOWN_VALUE; resume completes, stderr has "the resume's check forgave 1 error(s) in code the run has passed"; companies Before, After.
2. held value: `s = co.Stage` before wait, `pick(s)` (param `<"a"|"b">`) after; relaxed resume completes ("After a"); same run with heldTypes + all `declared` stripped is refused: MOVENG_CHECK with MOV_ENUM_UNKNOWN_VALUE (line 15) and MOV_CALL_ARG_TYPE (line 18).
3. broken line ahead: refused, `MOV_ENUM_UNKNOWN_VALUE (line 10): "a" isn't a value of "b" | "c"`; nothing after wrote.
4. state parked by earlier release (members stripped): refused, MOV_ENUM_UNKNOWN_VALUE (line 9) (the passed line).
5. exploratory (kept, stable): node `Card { stage: <crm-[:Company]->.`Stage`> }`, `show(node { stage: s })` after the wait, s read before it (write used `Stage: "b"` so the whole check has no other error).
   - relaxed: refused `MOVENG_CHECK: MOV_NODE_ARG_SHAPE (line 20): 'show' expects Card for 'card' (argument 1), and its `stage` is "a" | "b", not "b" | "c"`.
   - whole text check (members stripped): resume completes.
   => a real tightening; CHANGELOG says so (and the "only adds" line in the 0.16 Unreleased intro is now not strictly true; PM may want to reword it).
   Note: `node Card { ... }` build syntax is a parse error; only `node { ... }` builds.

Docs: host-families.md (Resume section: what a resume checks, forgiven log line, nativeCheck off); park_state.ts marker comment aligned with park-state.md (comment only); park-state.md already matched the code (no edit). Handbook: asks.ts new section a-waiting-run-is-checked-when-it-resumes with an engine claim; regenerated crates/movement-language/tests/handbook/programs.json and re-blessed answers.json (LF_BLESS cargo test, passes). CHANGELOG under Unreleased: 5 bullets.
Handbook jest (2 workers): all 760 pass after regeneration (one parity failure before regenerating the corpus; module_sections warnings are pre-existing console.warns).

Decisions: new handbook section placed before hand-off-to-a-new-run; test 5 kept as a regular (not exploratory) test.
Faults: none in engine/checker. Unproven: not run through lf serve / TS host path; nativeCheck-off claim in host-families is from the brief, not exercised.

## Fix round 1
1. CHANGELOG intro now: "A release of the 0.16 key: it adds, with one narrow tightening (a node field typed from a system's field, described below). **Which pins it reads:** `0.16.x`; apart from that, every program that checked and ran before checks and runs the same."
2. First resume bullet now says "Three rules: for a run parked by this release or later, a line the run has already passed is not held against it, so a system ...".
3. Handbook: removed the "A run saved before this check existed..." bullet in asks.ts. Corpus (programs.json, answers.json) unaffected (prose only); handbook jest `pnpm test -- --maxWorkers=2`: 11 suites, 761 tests pass (parity included).
4. Test "refused over a broken line still ahead" now calls savedWithTypes before restaging.
5. New fixture movements/resume_unsaved (a record `{ a: go, b: 1 }` held across the wait, named after it, a passed write broken by restage) and test "a refusal says which held value had no saved type": asserts MOV_ENUM_UNKNOWN_VALUE (line 10) and "the whole text was checked, because the run holds `d` and its type could not be saved". Passes.
6. park-state.md: added that the engine writes `declared` and `heldTypes` at every park from the check answer's `bindings`; a host never writes or edits them.
7. Fifth test title is now "a held stage no longer fits a node field that borrows the CRM stage".
Test: LF_BIN=target/debug/listen-fire LF_MODULES_DIR=modules LF_SERVE_MODULE=apps/cli/node_modules/.bin/serve-module node --conditions=movement-engine-internals --test --test-concurrency=1 --require tsx/cjs --require ./src/__test__/fakes_no_keep_alive.ts src/__test__/resume_check.test.ts -> 6 tests, 6 pass.
