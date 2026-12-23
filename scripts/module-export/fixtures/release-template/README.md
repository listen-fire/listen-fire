# The template's two workflows, as the tests read them

`check.yml` here is a copy of `.github/workflows/check.yml` of the module template repository, as its branch `release-workflow-five-jobs` holds it at commit `4b3eef0a16818574e27d625719ef54d9f15bad12` (2026-12-21).

`publish.yml` here is that commit's `.github/workflows/publish.yml` with npm taken out: the jobs `test`, `verify`, `judge` and `push-component`, and no `publish` job, `npm_only` input or tarball. A module with a component releases its component alone. The template repository takes this file as it is here; until it does, the move refuses the template's older `publish.yml` by name (it has a job `publish`).

The tests of `move-module.test.mjs` write modules from these two files, so a test passes on this text and not on a template that has moved on. To keep that from going stale unnoticed, `scripts/against-local-engine.sh` (the offline proof) compares these two files, byte for byte, with the two of the template it is given in `LF_MODULE_TEMPLATE`, and stops by name, before anything else, when either differs. A stop means the fixtures or the template copy is old: copy the template's files here and change the commit above, or bring the template copy up to date.
