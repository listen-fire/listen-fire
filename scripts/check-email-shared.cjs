#!/usr/bin/env node
// The email modules' shared files are copies, not a package: `@lf/resend`
// and `@lf/mailgun` each hold the adapter, the record and edge ids, the
// address helpers, the manifest builder and the tests and fixture that pin
// what a program reads. This check fails when a copy differs from the other,
// so a change made to one is made to both while both live in this
// repository. When a module moves to its own repository, the move deletes
// this script; the pinned fixture stays in each.
//
// Run by each email module's `code:type-check` and by CI beside the boundary
// scripts.
//
//   node scripts/check-email-shared.cjs

const fs = require('node:fs');
const path = require('node:path');

const MODULES = ['resend', 'mailgun'];

const SHARED = [
  'adapter.ts',
  'address.ts',
  'email_manifest.ts',
  'types.ts',
  '__test__/address.unit.test.ts',
  '__test__/description.fixture.json',
  '__test__/description.unit.test.ts',
  '__test__/edges_from.unit.test.ts',
];

const modulesDir = path.join(__dirname, '..', 'modules');
const [first, second] = MODULES.map((name) => path.join(modulesDir, name));

const differ = [];
for (const file of SHARED) {
  const read = (folder) => {
    try {
      return fs.readFileSync(path.join(folder, file));
    } catch {
      return null;
    }
  };
  const a = read(first);
  const b = read(second);
  if (a === null || b === null) {
    differ.push(`${file}: missing from ${[a === null ? `modules/${MODULES[0]}` : null, b === null ? `modules/${MODULES[1]}` : null].filter(Boolean).join(' and ')}`);
  } else if (!a.equals(b)) {
    differ.push(`${file}: modules/${MODULES[0]} and modules/${MODULES[1]} hold different copies`);
  }
}

if (differ.length > 0) {
  console.error(`check-email-shared: ${differ.length} shared file(s) differ; make the same change in both modules:`);
  for (const line of differ) console.error(`  ${line}`);
  process.exit(1);
}
console.log(`check-email-shared: the ${SHARED.length} shared files are the same in modules/${MODULES.join(' and modules/')}`);
