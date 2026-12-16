// The fake Airtable for the module test kit (`lf.kit.fake`): the shared fake
// services (@listen-fire/fake-channels), Airtable's routes under /airtable and
// the OAuth provider under /oauth. Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh account; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-airtable-kit-fake');
mkdirSync(parent, { recursive: true });
for (const name of readdirSync(parent)) {
  const pid = Number(name);
  let alive = false;
  try {
    process.kill(pid, 0);
    alive = true;
  } catch {
    // No such process: its fake is gone.
  }
  if (!alive) rmSync(join(parent, name), { recursive: true, force: true });
}
const own = join(parent, String(process.pid));
mkdirSync(own, { recursive: true });
process.chdir(own);

// The rows the kit reads: one more Company than Airtable's page of 100, so a
// list needs a second page as Airtable pages it, and a Contact linked to one of
// the first three Companies, the ones the kit follows. They are made through
// Airtable's own create route on this fake alone, so the shared default seed
// every other test reads stays as it is.
const COMPANIES = 101;

async function seed(address) {
  const create = async (table, fields) => {
    const response = await fetch(`${address}/v0/appTEST001/${table}`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ fields }),
    });
    if (!response.ok) throw new Error(`seeding ${table} answered HTTP ${response.status}: ${await response.text()}`);
    return (await response.json()).id;
  };
  const companies = [];
  for (let n = 1; n <= COMPANIES; n++) {
    companies.push(await create('tblCOMPANIES', { Name: `Company ${n}`, Stage: n % 2 === 0 ? 'Won' : 'Open', Tags: ['Warm'], Notes: `Seeded company ${n}` }));
  }
  await create('tblCONTACTS', { 'Full Name': 'Ada Lovelace', Email: 'ada@example.com', Company: [companies[0]] });
  await create('tblCONTACTS', { 'Full Name': 'Grace Hopper', Email: 'grace@example.com', Company: [companies[1]] });
}

// The kit shows what a fake prints; the seeding of every other fake service is left out. Errors still show.
const log = console.log;
console.log = (...args) => {
  const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(String(args[0]))?.[1];
  if (port === undefined) return;
  const address = `http://127.0.0.1:${port}/airtable`;
  seed(address).then(
    () => log(`listening ${address}`),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
