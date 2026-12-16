// The fake Granola for the module test kit (`lf.kit.fake`): the shared fake
// services (@listen-fire/fake-channels), Granola's routes under /granola. Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh account; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-granola-kit-fake');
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

// The notes the kit reads. Granola's API is a bearer key and two routes (a
// list of summaries, a note), and the fake lists every note in one page, so
// the kit is given more than the module's page of 30. Each note is seeded at a
// fixed time, through the shared fake's own seed route on this fake alone, so
// every fresh fake answers as the last did. Folders and attendees are on the
// first three, the notes the kit reads fields of.
const NOTES = 35;

function note(n) {
  const id = `not_${String(n).padStart(3, '0')}`;
  // Newest first by number, a minute apart, all in 2026.
  const stamp = new Date(Date.UTC(2026, 9, 1, 12, 0, 0) - n * 60_000).toISOString();
  return {
    entity_type: 'note',
    id,
    data: {
      id,
      object: 'note',
      title: `Meeting ${n}`,
      owner: { name: 'Priya Owner', email: 'priya@fund.example' },
      created_at: stamp,
      updated_at: stamp,
      calendar_event:
        n <= 3
          ? {
              event_title: `Meeting ${n}`,
              invitees: [{ email: 'ada@example.com' }],
              organiser: 'priya@fund.example',
              calendar_event_id: `evt_${n}`,
              scheduled_start_time: stamp,
              scheduled_end_time: stamp,
            }
          : null,
      attendees: n <= 3 ? [{ name: 'Ada Lovelace', email: 'ada@example.com' }] : [],
      folder_membership: n <= 3 ? [{ id: 'fld_deals', name: 'Deals' }] : [],
      summary_text: `We covered item ${n}.`,
      summary_markdown: null,
      transcript: n <= 3 ? [{ speaker: { source: 'microphone' }, text: `Hello from ${n}.`, start_time: stamp, end_time: stamp }] : null,
    },
  };
}

async function seed(upstream) {
  const entities = [];
  for (let n = 1; n <= NOTES; n++) entities.push(note(n));
  const response = await fetch(`${upstream}/admin/granola/seed`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ entities }),
  });
  if (!response.ok) throw new Error(`seeding answered HTTP ${response.status}: ${await response.text()}`);
}

// Granola pages its list (`page_size`, `cursor`, `hasMore`), and the shared
// fake answers every note in one page. This small server in front of it pages
// the list as Granola does and passes everything else through, so the kit sees
// a list that needs a second page without the shared fake changing for the
// tests that read it as it is.
const { createServer } = require('node:http');

function paged(upstream) {
  return createServer(async (req, res) => {
    const url = new URL(req.url, 'http://placeholder');
    const isList = req.method === 'GET' && url.pathname === '/granola/v1/notes';
    const pageSize = Number(url.searchParams.get('page_size') ?? 30);
    const offset = Number(url.searchParams.get('cursor') ?? 0);
    if (isList) {
      url.searchParams.delete('page_size');
      url.searchParams.delete('cursor');
    }
    const answer = await fetch(`${upstream}${url.pathname}${url.search}`, { method: req.method, headers: { authorization: req.headers.authorization ?? '' } });
    const body = await answer.text();
    res.statusCode = answer.status;
    res.setHeader('content-type', answer.headers.get('content-type') ?? 'application/json');
    if (!isList || !answer.ok) return res.end(body);
    const { notes } = JSON.parse(body);
    const next = offset + pageSize;
    res.end(JSON.stringify({ notes: notes.slice(offset, next), hasMore: next < notes.length, cursor: next < notes.length ? String(next) : null }));
  });
}

// The kit shows what a fake prints; the seeding of every other fake service is left out. Errors still show.
const log = console.log;
console.log = (...args) => {
  const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(String(args[0]))?.[1];
  if (port === undefined) return;
  const upstream = `http://127.0.0.1:${port}`;
  const front = paged(upstream);
  seed(upstream).then(
    () => front.listen(0, '127.0.0.1', () => log(`listening http://127.0.0.1:${front.address().port}/granola`)),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
