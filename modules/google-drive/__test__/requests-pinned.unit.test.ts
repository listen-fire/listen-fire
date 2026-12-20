// Each request both clients send is pinned against what the clients sent
// before googleapis and exponential-backoff were removed. The old Drive client
// (googleapis) and the old Sheets client were run once through a script, against
// the fake in packages/fake-channels; what they sent is kept in
// fixtures/old_requests.json. This test runs the same calls, in the same order,
// against the same fake, and compares every request: its method, its path, its
// query (values decoded), its type, its token and its body. A multipart body
// is compared byte for byte, its random boundary read as BOUNDARY. One change
// is deliberate: a file's bytes go in Google's resumable upload (a request
// that opens the session, then a PUT of the bytes), not in one multipart body,
// so those two calls are pinned as the module sends them now.

import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

import { GoogleDriveClient } from '../drive/drive_client';
import { GoogleSheetsApiClient } from '../sheets/api_client';

interface Pinned {
  call: string;
  method: string;
  path: string;
  query: Array<[string, string]>;
  contentType: string | null;
  authorization: string | null;
  body?: string | null;
  bodyBase64?: string;
}

const FIXTURE = JSON.parse(readFileSync(join(__dirname, 'fixtures/old_requests.json'), 'utf8')) as { requests: Pinned[] };
const FAKE = join(__dirname, '../../../packages/fake-channels/bin/fake-channels.cjs');

let fake: ChildProcess;
let base: string;

beforeAll(async () => {
  fake = spawn(process.execPath, [FAKE], { cwd: mkdtempSync(join(tmpdir(), 'gdrive-pinned-')), env: { ...process.env, FAKE_CHANNELS_PORT: '0' }, stdio: ['ignore', 'pipe', 'inherit'] });
  base = await new Promise<string>((found) => {
    createInterface({ input: fake.stdout! }).on('line', (line) => {
      const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
  });
}, 30_000);

afterAll(() => {
  fake.kill('SIGTERM');
});

/** What was sent, in the fixture's terms. */
function recorder(sent: Pinned[], call: () => string): typeof fetch {
  return async (input, init) => {
    const request = new Request(input as RequestInfo, init);
    const bytes = request.body === null ? null : Buffer.from(await request.clone().arrayBuffer());
    const url = new URL(request.url);
    let contentType = request.headers.get('content-type');
    let body = bytes?.toString('latin1') ?? null;
    const boundary = /boundary=(\S+)/.exec(contentType ?? '')?.[1];
    if (boundary !== undefined) {
      contentType = contentType!.replace(boundary, 'BOUNDARY');
      body = body!.split(boundary).join('BOUNDARY');
    }
    const raw = body === null ? null : Buffer.from(body, 'latin1');
    const text = raw !== null && /^[\x01-\x7f]*$/.test(body!) ? raw.toString('utf8') : undefined;
    sent.push({
      call: call(),
      method: request.method,
      path: url.pathname,
      query: [...url.searchParams.entries()],
      contentType,
      authorization: request.headers.get('authorization'),
      ...(raw === null ? {} : text !== undefined ? { body: text } : { bodyBase64: raw.toString('base64') }),
    });
    return fetch(request);
  };
}

it('sends what the old clients sent, request for request', async () => {
  await fetch(`${base}/admin/gdrive/seed`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      entities: [
        { entity_type: 'file', id: 'fold-briefs', data: { id: 'fold-briefs', name: 'Briefs', mimeType: 'application/vnd.google-apps.folder', parents: ['root'], webViewLink: 'https://drive.google.com/drive/folders/fold-briefs', content: null, size: null } },
        { entity_type: 'file', id: 'doc-template', data: { id: 'doc-template', name: 'Brief template', mimeType: 'application/vnd.google-apps.document', parents: ['fold-briefs'], webViewLink: 'https://docs.google.com/document/d/doc-template', content: 'Dear {{name}}', size: 13 } },
      ],
    }),
  });
  const sent: Pinned[] = [];
  let call = '';
  const send = recorder(sent, () => call);

  const drive = new GoogleDriveClient({ accessToken: async () => 'tok-drive', fetch: send, baseUrl: base });
  const driveSteps: Array<[string, () => Promise<unknown>]> = [
    ['findFolder', () => drive.findFolder({ name: "Bob's folder", parentId: 'fold-briefs' })],
    ['createFolder', () => drive.createFolder({ name: 'Clients', parentId: 'fold-briefs' })],
    ['createDocument', () => drive.createDocument({ name: 'Notes', content: 'hello\nworld', parentId: 'fold-briefs' })],
    ['uploadFile', () => drive.uploadFile({ name: 'report.pdf', parentId: 'fold-briefs', body: new Uint8Array([0x25, 0x50, 0x44, 0x46, 0x00, 0xff, 0x0d, 0x0a]), length: 8, mimeType: 'application/pdf' })],
    ['uploadFile untyped', () => drive.uploadFile({ name: 'blob', parentId: 'fold-briefs', body: new TextEncoder().encode('plain text'), length: 10 })],
    ['copyFile', () => drive.copyFile({ fileId: 'doc-template', name: 'Acme brief', parentId: 'fold-briefs' })],
    ['copyFile unnamed', () => drive.copyFile({ fileId: 'doc-template', parentId: 'fold-briefs' })],
    ['listChildren folder', () => drive.listChildren({ parentId: 'fold-briefs', kind: 'folder' })],
    ['listChildren file', () => drive.listChildren({ parentId: 'fold-briefs', kind: 'file' })],
    ['listChildren any', () => drive.listChildren({ parentId: 'fold-briefs', limit: 5 })],
    ['getFile', () => drive.getFile({ fileId: 'doc-template' })],
    ['getFile missing', () => drive.getFile({ fileId: 'nope' })],
    ['downloadFile', async () => {
      const { body } = await drive.downloadFile({ fileId: 'doc-template' });
      return new TextDecoder().decode(await new Response(body).arrayBuffer());
    }],
  ];
  const answers: Record<string, unknown> = {};
  for (const [name, step] of driveSteps) {
    call = `drive.${name}`;
    answers[call] = await step();
  }

  // The old Sheets client was given the fake's /sheets mount; one root now
  // serves both hosts, so the paths are the same relative to the root.
  const sheets = new GoogleSheetsApiClient({ accessToken: async () => 'tok-sheets', fetch: send, baseUrl: base });
  const ss = 'test-spreadsheet-001';
  const sheetSteps: Array<[string, () => Promise<unknown>]> = [
    ['listSheets', () => sheets.listSheets({ spreadsheetId: ss })],
    ['listTables', () => sheets.listTables({ spreadsheetId: ss })],
    ['listNamedRanges', () => sheets.listNamedRanges({ spreadsheetId: ss })],
    ['getRangeValues', () => sheets.getRangeValues({ spreadsheetId: ss, range: "'Companies'!A2:B3" })],
    ['getSheetLayout', () => sheets.getSheetLayout({ spreadsheetId: ss, sheetId: 0 })],
    ['getTableColumns', () => sheets.getTableColumns({ spreadsheetId: ss, tableId: 'table-companies' })],
    ['addTableRow', () => sheets.addTableRow({ spreadsheetId: ss, tableId: 'table-companies', valuesByColumn: [{ columnIndex: 0, value: 'Acme', columnType: 'TEXT' }, { columnIndex: 2, value: 'acme.com', columnType: 'TEXT' }] })],
    ['getTableRows', () => sheets.getTableRows({ spreadsheetId: ss, tableId: 'table-companies' })],
    ['updateTableRow', () => sheets.updateTableRow({ spreadsheetId: ss, tableId: 'table-companies', rowNumber: 2, valuesByColumn: [{ columnIndex: 1, value: 'Seed', columnType: 'TEXT' }] })],
    ['addRow', () => sheets.addRow({ spreadsheetId: ss, sheetId: 0, row: { A: 'Beta', B: 'Series A' } })],
    ['setCellValue', () => sheets.setCellValue({ spreadsheetId: ss, sheetId: 0, rowIndex: 4, columnIndex: 1, value: 42 })],
    ['addNamedRange', () => sheets.addNamedRange({ spreadsheetId: ss, name: 'Total', range: { sheetId: 0, rowIndex: 4, columnIndex: 1 } })],
    ['setNamedRangeValue', () => sheets.setNamedRangeValue({ spreadsheetId: ss, namedRangeId: 'nr-fx', value: 1.27 })],
    ['createSpreadsheet', () => sheets.createSpreadsheet({ title: 'Report' })],
    ['addWriterPermission', () => sheets.addWriterPermission({ spreadsheetId: ss, email: 'a@example.com' })],
  ];
  for (const [name, step] of sheetSteps) {
    call = `sheets.${name}`;
    answers[call] = await step();
  }

  expect(sent.map((r) => r.call)).toEqual(FIXTURE.requests.map((r) => r.call));
  for (const [i, pinned] of FIXTURE.requests.entries()) expect(sent[i]).toEqual(pinned);
  // The answers read as they did: a missing file is absent, a download is its bytes.
  expect(answers['drive.getFile missing']).toBeNull();
  expect(answers['drive.downloadFile']).toBe('Dear {{name}}');
  expect(answers['drive.copyFile']).toMatchObject({ name: 'Acme brief', size: 13 });
}, 60_000);
