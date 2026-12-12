// The fake Jev for the module test kit (`lf.kit.fake`), and for a project run
// against by hand:
//   node --require tsx/cjs modules/jev/__test__/serve_fake.ts [key]
// Prints `listening <url>` once it answers.

import { startFakeJev } from './fake_jev';

async function main(): Promise<void> {
  const fake = await startFakeJev({ key: process.argv[2] ?? 'kit-token' });
  console.log(`listening ${fake.url}`);
}

main().catch((error: unknown) => {
  console.error(error);
  process.exit(1);
});
