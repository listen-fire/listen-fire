# Task 6 report
Status: DONE. Added loadInstalledModules (installed.ts), exported with InstalledModuleRefused and InstalledRefusalCode (index.ts; verifyInstalled/ModuleVerdict/VerifiedModule no longer exported from index, tests import them from ../installed). createEmbeddedHost refuses two modules of one adapter type.
Tests: embed full set 290 passed; type-check clean.
Peer floor: engine-contracts >=0.16.6, from `changeset status --verbose --since=main` ("@listen-fire/engine-contracts -> 0.16.6").
Calls: bare module label in the duplicate text is its adapter type (the brief's expected text); modules load concurrently after all verdicts pass; tests did not first run red (code and tests written together).

## Fix round 1
1. Test asserts the second argument of `loadComponentBytes` exactly (`name` airtable, `shown`, `reaches` from the shared `AIRTABLE_REACHES` constant the lock helper also uses). Red run: code passing `reaches: []` failed with `Expected reaches ["api.airtable.com"], Received []` ("Tests: 1 failed, 225 passed, 226 total" on installed.unit); restored, green.
2. `shown` is now `lf-modules/${name}/module.wasm` (full lock name), `name` stays bare.
3. Added a test: a remote and an mcp lock entry are each refused by `loadInstalledModules` with MODULE_KIND_NOT_INSTALLABLE and `loadComponentBytes` is not called.
4. Changeset rewritten in plain words, no constant names, no number.
Commands: `corepack pnpm --filter @listen-fire/embed test -- --maxWorkers=2 installed.unit` -> 291 passed (jest matched the whole package); full embed set -> "Tests: 291 passed, 291 total"; `code:type-check` clean.
