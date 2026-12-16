// The fake Dropbox for the module test kit (`lf.kit.fake`): the shared fake
// services (@listen-fire/fake-channels), Dropbox's routes under /dropbox. Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh account; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-dropbox-kit-fake');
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

// The shared fake already holds /Deals and one file in it, at fixed times (Dropbox
// entries carry none). The kit follows the links of the first three records of a
// list, so a folder under /Deals gives the walk a second level, and a file at the root gives the root a file to list.
// The fake lists a folder in one answer, as the module reads it.
async function seed(upstream) {
  const response = await fetch(`${upstream}/admin/dropbox/seed`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      entities: [
        { entity_type: 'entry', id: '/Deals/2024', data: { path: '/Deals/2024', name: '2024', isFolder: true, size: null, content: null } },
        { entity_type: 'entry', id: '/readme.txt', data: { path: '/readme.txt', name: 'readme.txt', isFolder: false, size: 12, content: 'Hello Dropbox' } },
      ],
    }),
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
    () => log(`listening ${upstream}/dropbox`),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
