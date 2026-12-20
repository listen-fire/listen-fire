// The fake Affinity for the module test kit (`lf.kit.fake`): the deal sync's
// fake (real_engine/fake_affinity_server.ts) over a default workspace. Run with
// `--require tsx/cjs`, as `lf.kit.fake` says. Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that.

const { mkdtempSync, writeFileSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const dir = mkdtempSync(join(tmpdir(), 'lf-affinity-kit-fake-'));
const plan = join(dir, 'plan.json');
const log = join(dir, 'requests.log');
writeFileSync(log, '');
writeFileSync(
  plan,
  JSON.stringify({
    owners: ['daria@project-a.vc'],
    portfolio: true,
    // Every edge the kit's read follows needs something to land on.
    personList: true,
    history: true,
    // A custom person or organization reference field is write only in the module's catalog, and the kit reads every edge the catalog says it can.
    withoutReferenceFields: true,
    // Affinity pages a read by 500: the kit needs a collection that takes a second page.
    organisations: Array.from({ length: 501 }, (_, n) => ({ name: `Kit company ${String(n + 1).padStart(3, '0')}`, domain: `kit-company-${n + 1}.example` })),
    deals: [
      {
        name: 'Veltha',
        host: 'veltha.example',
        founders: [{ first: 'Ada', last: 'Veltha', linkedin: 'https://www.linkedin.com/in/ada-veltha' }],
        seed: 'synced',
        portfolio: { dealCreated: '2026-05-01T00:00:00.000Z', ownership: '12%' },
      },
    ],
  }),
);

// The server says `listening on <port>`; the kit reads `listening <url>`.
const write = process.stdout.write.bind(process.stdout);
process.stdout.write = (chunk, ...rest) => {
  const port = /listening on (\d+)/.exec(String(chunk))?.[1];
  return port === undefined ? write(chunk, ...rest) : write(`listening http://127.0.0.1:${port}\n`, ...rest);
};
process.argv = [process.argv[0], process.argv[1], plan, log];
require('./real_engine/fake_affinity_server.ts');
