// The fake Evertrace for the module test kit (`lf.kit.fake`): the shared fake
// services (@listen-fire/fake-channels), Evertrace's routes under /evertrace.
// Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh account; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-evertrace-kit-fake');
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

// The workspace the kit reads. The shared fake seeds its own at the time it
// starts, so every start would differ from the last by the clock, and a trouble
// pass would see the difference as the module's fault. This replaces that seed
// with one at fixed times. It holds 101 signals, one more than a page of 100,
// so a read needs a second page; the first three carry every link a signal has
// (taggings, an experience, an education), the kit following links of only the
// first three records of a list.
const WS = 'ws_dev_loop';
const NOW = Date.UTC(2026, 9, 1, 12, 0, 0);
const DAY = 24 * 60 * 60 * 1000;
const SIGNALS = 101;

const ORIGINAL_TYPES = ['signal', 'search', 'list', 'listEntry', 'company', 'education', 'screening', 'view'];

function workspace() {
  const northwind = {
    id: 'exe_1', source: 'evertrace', name: 'Northwind Robotics', websiteUrl: 'https://northwind.robotics', customerSegment: 'B2B',
    sourceUrl: null, logoUrl: null, employeeCount: 42, createdAt: NOW - 200 * DAY, updatedAt: NOW - 10 * DAY,
  };
  const bluepeak = {
    id: 'exe_2', source: 'evertrace', name: 'Bluepeak Systems', websiteUrl: 'https://bluepeak.systems', customerSegment: 'B2B',
    sourceUrl: null, logoUrl: null, employeeCount: 11, createdAt: NOW - 400 * DAY, updatedAt: NOW - 30 * DAY,
  };
  const stanford = { id: 'ede_1', name: 'Stanford University', sourceUrl: null, logoUrl: null, studentCount: 17000, createdAt: NOW - 3000 * DAY, updatedAt: NOW - 3000 * DAY };
  const mit = { id: 'ede_2', name: 'MIT', sourceUrl: null, logoUrl: null, studentCount: 11000, createdAt: NOW - 3000 * DAY, updatedAt: NOW - 3000 * DAY };

  const tagging = (id, signalId, key) => ({ id, key, namespace: 'signal_type', signalId, createdAt: NOW, updatedAt: NOW });
  const bare = { imageUrl: null, description: null, githubSlug: null, linkedinIdIm: null, twitterId: null, email: null, stealthSign: null, stealthReason: null, summary: null, region: null, unipileMessagesCount: 0, unipileInvitationsCount: 0 };

  const signals = [
    {
      ...bare, id: 'sig_1', score: 8, source: 'linkedin', firstName: 'Priya', lastName: 'Narayanan', nationality: 'American', city: 'San Francisco',
      country: 'United States', gender: 'woman', linkedinIdStr: 'priya-narayanan', signalHash: 'hash_sig_1', profileAccuracy: 'high', age: '30 to 34',
      discoveredAt: NOW - 1 * DAY, summary: 'Left stealth to found a robotics company.', createdAt: NOW - 1 * DAY, taggings: [tagging('tg_1', 'sig_1', 'New Company')],
      experiences: [{ id: 'exp_1', signalId: 'sig_1', experienceEntityId: northwind.id, title: 'Founder & CEO', location: 'San Francisco', companyName: northwind.name, indexOrder: 0, startDate: '2026-06', endDate: null, createdAt: NOW, updatedAt: NOW, entity: northwind }],
      educations: [{ id: 'edu_1', signalId: 'sig_1', educationEntityId: stanford.id, degree: 'BS Computer Science', schoolName: stanford.name, indexOrder: 0, startDate: '2014', endDate: '2018', createdAt: NOW, updatedAt: NOW, entity: stanford }],
    },
    {
      ...bare, id: 'sig_2', score: 6, source: 'linkedin', firstName: 'Marcus', lastName: 'Webb', nationality: 'British', city: 'London', country: 'United Kingdom', gender: 'man',
      linkedinIdStr: 'marcus-webb', signalHash: 'hash_sig_2', profileAccuracy: 'medium', age: '35 to 39', discoveredAt: NOW - 3 * DAY, stealthSign: 'title change',
      stealthReason: 'New LinkedIn headline: "Building something new."', createdAt: NOW - 3 * DAY, taggings: [tagging('tg_2', 'sig_2', 'Stealth Position')],
      experiences: [{ id: 'exp_2', signalId: 'sig_2', experienceEntityId: null, title: 'Stealth', location: 'London', companyName: null, indexOrder: 0, startDate: '2026-05', endDate: null, createdAt: NOW, updatedAt: NOW, entity: null }],
      educations: [{ id: 'edu_2', signalId: 'sig_2', educationEntityId: mit.id, degree: 'MBA', schoolName: mit.name, indexOrder: 0, startDate: '2012', endDate: '2014', createdAt: NOW, updatedAt: NOW, entity: mit }],
    },
    {
      ...bare, id: 'sig_3', score: 5, source: 'linkedin', firstName: 'Ana', lastName: 'Costa', nationality: 'Portuguese', city: 'Lisbon', country: 'Portugal', gender: 'woman',
      linkedinIdStr: 'ana-costa', signalHash: 'hash_sig_3', profileAccuracy: 'medium', age: '25 to 29', discoveredAt: NOW - 5 * DAY, createdAt: NOW - 5 * DAY,
      taggings: [tagging('tg_3', 'sig_3', 'Left Position')],
      experiences: [{ id: 'exp_3', signalId: 'sig_3', experienceEntityId: bluepeak.id, title: 'Former VP Engineering', location: 'Lisbon', companyName: bluepeak.name, indexOrder: 0, startDate: '2022-01', endDate: '2026-08', createdAt: NOW, updatedAt: NOW, entity: bluepeak }],
      educations: [],
    },
    {
      ...bare, id: 'sig_4', score: 7, source: 'patent-office', firstName: 'Kenji', lastName: 'Sato', nationality: 'Japanese', city: 'Tokyo', country: 'Japan', gender: 'man',
      linkedinIdStr: 'kenji-sato', signalHash: 'hash_sig_4', profileAccuracy: 'high', age: '40 to 44', discoveredAt: NOW - 7 * DAY, summary: 'Filed a new patent in battery chemistry.',
      createdAt: NOW - 7 * DAY, taggings: [tagging('tg_4', 'sig_4', 'New Patent')], experiences: [], educations: [],
    },
  ];
  // The rest are plain: found one a day further back each, to make the list longer than a page.
  for (let n = 5; n <= SIGNALS; n++) {
    signals.push({
      ...bare, id: `sig_${n}`, score: 4, source: 'linkedin', firstName: `Founder${n}`, lastName: 'Example', nationality: 'American', city: 'Austin', country: 'United States', gender: 'woman',
      linkedinIdStr: `founder-${n}`, signalHash: `hash_sig_${n}`, profileAccuracy: 'medium', age: '30 to 34', discoveredAt: NOW - n * DAY, createdAt: NOW - n * DAY,
      taggings: [tagging(`tg_${n}`, `sig_${n}`, 'New Company')], experiences: [], educations: [],
    });
  }

  const search = (id, emoji, title, orderIndex, filters) => ({
    id, workspaceId: WS, emoji, title, createdBy: 'usr_1', updatedBy: 'usr_1', createdAt: NOW, updatedAt: NOW, visitedAt: NOW, visitedBy: 'usr_1', orderIndex, sharees: [],
    filters: filters.map(([key, operator, value], i) => ({ id: `sfr_${id}_${i}`, searchId: id, key, operator, value, workspaceId: WS, createdAt: NOW, updatedAt: NOW })),
  });
  const list = (id, name) => ({ id, workspaceId: WS, createdBy: 'usr_1', name, createdAt: NOW, updatedAt: NOW });
  const row = (entity_type, data) => ({ entity_type, id: data.id, data });

  return [
    row('company', northwind), row('company', bluepeak), row('education', stanford), row('education', mit),
    ...signals.map((s) => row('signal', s)),
    row('search', search('srch_1', '🕵️', 'Stealth founders', '0', [['status', 'in', '["Stealth Position"]']])),
    row('search', search('srch_2', '🌍', 'Strong outside Japan', '1', [['score', 'gte', '7'], ['country', 'not_in', 'Japan']])),
    row('list', list('list_1', 'Pipeline')),
    row('list', list('list_2', 'Watchlist')),
    row('listEntry', { id: 'entry_1', workspaceId: WS, listId: 'list_1', signalId: 'sig_1', addedBy: 'usr_1', createdAt: NOW, updatedAt: NOW }),
  ];
}

async function seed(upstream) {
  for (const type of ORIGINAL_TYPES) {
    const response = await fetch(`${upstream}/admin/evertrace/${type}/state`, { method: 'DELETE' });
    if (!response.ok) throw new Error(`clearing ${type} answered HTTP ${response.status}: ${await response.text()}`);
  }
  const response = await fetch(`${upstream}/admin/evertrace/seed`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ entities: workspace() }),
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
    () => log(`listening ${upstream}/evertrace`),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
