# The template's two workflows, as the tests read them

`check.yml` and `publish.yml` here are copies of `.github/workflows/check.yml` and `.github/workflows/publish.yml` of the module template repository, as its branch `release-workflow-five-jobs` holds them at commit `4b3eef0a16818574e27d625719ef54d9f15bad12` (the last commit that changed either file; 2026-12-21).

The tests of `move-module.test.mjs` write modules from these two files, so a test passes on this text and not on a template that has moved on. To keep that from going stale unnoticed, `scripts/against-local-engine.sh` (the offline proof) compares these two files, byte for byte, with the two of the template it is given in `LF_MODULE_TEMPLATE`, and stops by name, before anything else, when either differs. A stop means the fixtures or the template copy is old: copy the template's files here and change the commit above, or bring the template copy up to date.
