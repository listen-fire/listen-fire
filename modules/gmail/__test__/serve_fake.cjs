// The fake Gmail for the module test kit (`lf.kit.fake`): the shared fake
// services (@listen-fire/fake-channels), Gmail's routes at its root (`/gmail/v1`, `/oauth`). Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh account; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-gmail-kit-fake');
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

// The mailbox the kit reads: four messages in the inbox, at fixed times (the
// shared fake would stamp the clock on one it makes), and a conversation
// among them so a reply has a message to answer. The fake puts the newest first
// and gives two messages a page, so a walk of the mailbox has a next page to follow. The first
// carries a file, so the walk of a message's attachments has one to list.
const MESSAGES = [
  { id: 'kit-1', threadId: 'kit-t1', subject: 'Q3 question', from: 'Rita Okoye <rita@acme.example>', bodyText: 'Can you send the figures?', date: '2026-10-01T12:03:00Z', attachments: [{ filename: 'figures.csv', contentType: 'text/csv', content: 'a,b\n1,2\n' }] },
  { id: 'kit-2', threadId: 'kit-t2', subject: 'Acme intro', from: 'Ben Hall <ben@acme.example>', bodyText: 'Pleased to meet you.', date: '2026-10-01T12:02:00Z' },
  { id: 'kit-3', threadId: 'kit-t3', subject: 'Newsletter', from: 'news@example.com', bodyHtml: '<p>This <b>week</b></p>', date: '2026-10-01T12:01:00Z' },
  { id: 'kit-4', threadId: 'kit-t4', subject: 'Receipt', from: 'billing@example.com', bodyText: 'Thanks for your order.', date: '2026-10-01T12:00:00Z' },
];

async function seed(upstream) {
  for (const message of MESSAGES) {
    const response = await fetch(`${upstream}/fake-gmail/messages`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(message),
    });
    if (!response.ok) throw new Error(`seeding answered HTTP ${response.status}: ${await response.text()}`);
  }
  const sized = await fetch(`${upstream}/fake-gmail/page-size`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ size: 2 }),
  });
  if (!sized.ok) throw new Error(`setting the page size answered HTTP ${sized.status}: ${await sized.text()}`);
}

// The kit shows what a fake prints; the seeding of every other fake service is left out. Errors still show.
const log = console.log;
console.log = (...args) => {
  const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(String(args[0]))?.[1];
  if (port === undefined) return;
  const upstream = `http://127.0.0.1:${port}`;
  seed(upstream).then(
    () => log(`listening ${upstream}`),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
