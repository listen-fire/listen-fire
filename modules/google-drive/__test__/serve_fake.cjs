// The fake Google Drive and Sheets for the module test kit (`lf.kit.fake`):
// the shared fake services (@listen-fire/fake-channels), with Drive's routes
// (`/drive/v3`, `/upload/drive/v3`), Sheets' (`/v4/spreadsheets`) and the
// sign in (`/oauth`) at its root. Prints `listening <url>` once it answers.
//
// It runs in this process, not as a child: the kit stops a fake by killing it,
// and a child would outlive that. Its data lives in a folder of its own, so
// each start is a fresh account; a folder left by a killed fake is removed by
// the next start.

const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-google-drive-kit-fake');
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

// The shared fake seeds a Deals folder holding a memo, and two spreadsheets in
// its Sheets store only. A spreadsheet is a Drive file too, so Drive is told
// of both here, for a grant of one to find it; a template the app may copy;
// and a folder inside Deals, so a folder's folders have one to read.
// `lf.kit.state` grants the folder and the spreadsheets.
const SPREADSHEET = 'application/vnd.google-apps.spreadsheet';
const FOLDER = 'application/vnd.google-apps.folder';
const FILES = [
  { id: 'test-spreadsheet-001', name: 'Pipeline Sheet', mimeType: SPREADSHEET, parents: ['root'] },
  { id: 'test-spreadsheet-plain', name: 'Dealflow Log', mimeType: SPREADSHEET, parents: ['root'] },
  { id: 'doc-template', name: 'Brief template', mimeType: 'application/vnd.google-apps.document', parents: ['fold-deals'], content: 'Dear {{name}}' },
  { id: 'fold-term-sheets', name: 'Term sheets', mimeType: FOLDER, parents: ['fold-deals'] },
];

async function seed(upstream) {
  const entities = FILES.map((file) => ({
    entity_type: 'file',
    id: file.id,
    data: { webViewLink: `https://drive.google.com/file/d/${file.id}`, content: null, size: null, ...file },
  }));
  const response = await fetch(`${upstream}/admin/gdrive/seed`, {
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
    () => log(`listening ${upstream}`),
    (error) => {
      console.error(error);
      process.exit(1);
    },
  );
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
