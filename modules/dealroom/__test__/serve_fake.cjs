// The fake Dealroom for the module test kit (`lf.kit.fake`): the shared fake
// services (@listen-fire/fake-channels), Dealroom's routes under /dealroom. Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh account; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-dealroom-kit-fake');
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

// The shared fake already holds a small Dealroom, all at fixed times (8
// companies, 6 investors, rounds, people, funds and their joins), the first
// three companies carrying every relation. Dealroom pages a search at 100, so
// the kit is given 101 more companies to need a second page, each at a fixed
// time and with no relations of their own.
const EXTRA_COMPANIES = 101;

function company(n) {
  const id = String(1000 + n);
  const day = String((n % 28) + 1).padStart(2, '0');
  return {
    entity_type: 'company',
    id,
    data: {
      id,
      name: `Bulk Company ${n}`,
      path: `bulk-company-${n}`,
      tagline: `Company ${n}`,
      about: `Seeded company number ${n}.`,
      website_url: `https://bulk${n}.example`,
      linkedin_url: null,
      twitter_url: null,
      employees: '2-10',
      employees_latest: 5,
      growth_stage: 'early stage',
      company_status: 'active',
      launch_year: 2024,
      launch_month: 1,
      industries: [{ id: 101, name: 'Fintech' }],
      sub_industries: [],
      technologies: [],
      tags: [],
      hq_locations: [],
      job_openings: 0,
      patents_count: 0,
      has_strong_founder: false,
      has_super_founder: false,
      has_promising_founder: false,
      last_updated: `2026-05-${day}T09:00:00+00:00`,
      last_updated_utc: `2026-05-${day} 09:00:00`,
      created_utc: `2024-01-${day} 12:00:00`,
    },
  };
}

async function seed(upstream) {
  const entities = [];
  for (let n = 1; n <= EXTRA_COMPANIES; n++) entities.push(company(n));
  const response = await fetch(`${upstream}/admin/dealroom/seed`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ entities }),
  });
  if (!response.ok) throw new Error(`seeding answered HTTP ${response.status}: ${await response.text()}`);
}

// The kit shows what a fake prints; the seeding of every other fake service is left out. Errors still show.
const log = console.log;
console.log = (...args) => {
  const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(String(args[0]))?.[1];
  if (port === undefined) return;
  const upstream = `http://127.0.0.1:${port}`;
  seed(upstream).then(
    () => log(`listening ${upstream}/dealroom`),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
