// The fake Slack Web API for the module test kit (`lf.kit.fake`): the shared
// fake services (@listen-fire/fake-channels), Slack's routes under /slack,
// which is the base URL the module's client appends each method to. Prints
// `listening <url>` once it answers and the workspace below is in place.
//
// The shared fake already holds a small workspace at fixed times: three
// channels (general, dealflow, portfolio), three users, and in dealflow two
// messages, one with a reply. This adds to it, at fixed ids and times:
//  - 201 messages in general, so a read of its history (pages of 200) needs a
//    second page; the oldest also has a reaction;
//  - a thread in general: its root, 1750003000.000100, carries a file and has
//    two replies. The root is the newest message, because the kit follows the
//    links of the first three messages a read gives, newest first, and the
//    file must be among them.
// A message a program posts is numbered from a fixed second (FAKE_SLACK_TS_BASE),
// so every run of one program writes the same id.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh workspace; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-slack-kit-fake');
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

const HISTORY_PAGE = 200;
const GENERAL = 'C001';

/** A message at a fixed time: seconds from the epoch, a point, six digits. */
const stamp = (seconds, micro = 0) => `${seconds}.${String(micro).padStart(6, '0')}`;

function messages() {
  const rows = [];
  for (let n = 1; n <= HISTORY_PAGE + 1; n++) {
    const ts = stamp(1750000000 + n * 10, 100);
    rows.push({
      entity_type: 'message',
      id: ts,
      data: {
        channel: GENERAL,
        ts,
        user: n % 2 === 0 ? 'U001' : 'U002',
        text: `General message ${n}`,
        ...(n === 1 ? { reactions: [{ name: 'eyes', users: ['U001'], count: 1 }] } : {}),
      },
    });
  }
  const root = stamp(1750003000, 100);
  // The file the root shares, as Slack holds it: `files.info` finds it by id, and its link serves these 18 bytes.
  rows.push({ entity_type: 'file', id: 'F001', data: { name: 'term-sheet.txt', mimetype: 'text/plain', content: 'Term sheet v1 text' } });
  rows.push({
    entity_type: 'message',
    id: root,
    data: {
      channel: GENERAL,
      ts: root,
      user: 'U001',
      text: 'A thread starts here',
      thread_ts: root,
      reply_count: 2,
      files: [{ id: 'F001', name: 'term-sheet.txt', mimetype: 'text/plain', size: 18, url_private: 'http://files.invalid/F001' }],
    },
  });
  for (const [n, user] of [[1, 'U002'], [2, 'U001']]) {
    const ts = stamp(1750003000 + n, 200);
    rows.push({ entity_type: 'message', id: ts, data: { channel: GENERAL, ts, user, text: `Thread reply ${n}`, thread_ts: root } });
  }
  return rows;
}

async function seed(upstream) {
  const response = await fetch(`${upstream}/admin/slack/seed`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ entities: messages() }),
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
    () => log(`listening ${upstream}/slack`),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
process.env.FAKE_SLACK_TS_BASE = '1760000000';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
