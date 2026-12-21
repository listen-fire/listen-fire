// How both clients reach Google beyond the requests pinned elsewhere: an id
// or a name that is not a plain word reaches Google as itself, and each
// source of a wait is honoured the kit's way.

import { WriteMayHaveAppliedError } from 'module-kit';
import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { GoogleDriveClient, driveQueryText } from '../drive/drive_client';
import { GoogleSheetsApiClient } from '../sheets/api_client';

interface Sent {
  method: string;
  url: URL;
  body: string | null;
}

/** A fetch that answers each request from `answers` in turn, keeping what was sent. */
function scripted(answers: Array<Response | Error>): { sent: Sent[]; fetch: typeof fetch } {
  const sent: Sent[] = [];
  return {
    sent,
    fetch: async (input, init) => {
      const request = new Request(input as RequestInfo, init);
      sent.push({ method: request.method, url: new URL(request.url), body: request.body === null ? null : await request.text() });
      const next = answers.shift();
      if (next === undefined) throw new Error('no answer left');
      if (next instanceof Error) throw next;
      return next;
    },
  };
}

const json = (status: number, payload: unknown, headers: Record<string, string> = {}) =>
  new Response(JSON.stringify(payload), { status, headers: { 'content-type': 'application/json', ...headers } });

/** Waits recorded instead of slept; the jitter pinned at its ceiling. */
function noWaiting(): { waits: number[]; retry: { sleep: (ms: number) => Promise<void>; random: () => number } } {
  const waits: number[] = [];
  return { waits, retry: { sleep: async (ms) => void waits.push(ms), random: () => 1 } };
}

const lostConnection = () => Object.assign(new TypeError('fetch failed'), { cause: { code: 'ECONNRESET' } });
const refusedConnection = () => Object.assign(new TypeError('fetch failed'), { cause: { code: 'ECONNREFUSED' } });

describe('ids and names reach Google as themselves', () => {
  const awkward = "it's a/b?c#d \\ e";

  it('Drive: an id in a path is encoded, and in a query is quoted the way Drive reads it', async () => {
    const { sent, fetch } = scripted([json(200, { id: 'x' }), json(200, { files: [] }), json(200, { id: 'c' })]);
    const drive = new GoogleDriveClient({ accessToken: async () => 't', fetch, baseUrl: 'https://drive.test' });
    await drive.getFile({ fileId: awkward });
    await drive.findFolder({ name: awkward, parentId: awkward });
    await drive.copyFile({ fileId: awkward, parentId: 'p' });
    expect(sent[0].url.pathname).toBe('/drive/v3/files/it\'s%20a%2Fb%3Fc%23d%20%5C%20e');
    expect(sent[0].url.search).toBe('?fields=id%2Cname%2CmimeType%2CwebViewLink%2Csize%2Ctrashed');
    expect(sent[1].url.searchParams.get('q')).toBe(
      "name = 'it\\'s a/b?c#d \\\\ e' and 'it\\'s a/b?c#d \\\\ e' in parents and mimeType = 'application/vnd.google-apps.folder' and trashed = false",
    );
    expect(sent[2].url.pathname).toBe('/drive/v3/files/it\'s%20a%2Fb%3Fc%23d%20%5C%20e/copy');
    expect(driveQueryText("a'b\\c")).toBe("a\\'b\\\\c");
  });

  it('Sheets: a spreadsheet id in a path is encoded', async () => {
    const { sent, fetch } = scripted([json(200, { sheets: [] }), json(200, {})]);
    const sheets = new GoogleSheetsApiClient({ accessToken: async () => 't', fetch, baseUrl: 'https://sheets.test' });
    await sheets.listSheets({ spreadsheetId: 'a/b?c' });
    await sheets.addWriterPermission({ spreadsheetId: 'a/b?c', email: 'x@example.com' });
    expect(sent[0].url.pathname).toBe('/v4/spreadsheets/a%2Fb%3Fc');
    expect(sent[1].url.pathname).toBe('/drive/v3/files/a%2Fb%3Fc/permissions');
  });

  it('Drive: a file it does not have reads as absent; a copy of one fails naming the status, as not applied', async () => {
    const { fetch } = scripted([json(404, { error: { code: 404 } }), json(404, { error: { code: 404, message: 'File not found: nope.' } })]);
    const drive = new GoogleDriveClient({ accessToken: async () => 't', fetch });
    expect(await drive.getFile({ fileId: 'nope' })).toBeNull();
    const failed = drive.copyFile({ fileId: 'nope', parentId: 'p' });
    await expect(failed).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(failed).rejects.toMatchObject({ status: 404, message: expect.stringMatching(/copying nope failed: HTTP 404: .*File not found/) });
  });
});

describe('each source of a wait', () => {
  it('a 429 waits the seconds Google states in Retry-After', async () => {
    const { waits, retry } = noWaiting();
    const { sent, fetch } = scripted([json(429, {}, { 'retry-after': '3' }), json(200, { sheets: [] })]);
    const sheets = new GoogleSheetsApiClient({ accessToken: async () => 't', fetch, retry });
    await sheets.listSheets({ spreadsheetId: 's' });
    expect([sent.length, waits]).toEqual([2, [3000]]);
  });

  it('a 503 with no Retry-After, and a lost connection on a read, wait the exponential backoff', async () => {
    const { waits, retry } = noWaiting();
    const { sent, fetch } = scripted([json(503, {}), lostConnection(), json(200, { files: [] })]);
    const drive = new GoogleDriveClient({ accessToken: async () => 't', fetch, retry });
    expect(await drive.listChildren({ parentId: 'p' })).toEqual([]);
    expect([sent.length, waits]).toEqual([3, [500, 1000]]);
  });

  it('a read is tried four times in all, then fails naming the status', async () => {
    const { waits, retry } = noWaiting();
    const { sent, fetch } = scripted([json(500, {}), json(500, {}), json(500, {}), json(500, { error: 'still down' })]);
    const sheets = new GoogleSheetsApiClient({ accessToken: async () => 't', fetch, retry });
    await expect(sheets.listTables({ spreadsheetId: 's' })).rejects.toThrow(/HTTP 500 after 4 attempts/);
    expect([sent.length, waits]).toEqual([4, [500, 1000, 2000]]);
  });

  it('a write answered 500 is not sent again: it may have been applied', async () => {
    const { waits, retry } = noWaiting();
    const { sent, fetch } = scripted([json(500, { error: 'boom' })]);
    const sheets = new GoogleSheetsApiClient({ accessToken: async () => 't', fetch, retry });
    await expect(sheets.createSpreadsheet({ title: 'Report' })).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    expect([sent.length, waits]).toEqual([1, []]);
  });

  it('a write is sent again after a 429, or a connection never made', async () => {
    const { waits, retry } = noWaiting();
    const { sent, fetch } = scripted([json(429, {}), refusedConnection(), json(200, { id: 'f', webViewLink: '' })]);
    const drive = new GoogleDriveClient({ accessToken: async () => 't', fetch, retry });
    expect(await drive.createFolder({ name: 'n', parentId: 'p' })).toEqual({ id: 'f', webViewLink: '' });
    expect([sent.length, waits]).toEqual([3, [500, 1000]]);
  });

  it('a write whose connection was lost after it was sent is not sent again', async () => {
    const { retry } = noWaiting();
    const { sent, fetch } = scripted([lostConnection()]);
    const drive = new GoogleDriveClient({ accessToken: async () => 't', fetch, retry });
    await expect(drive.createDocument({ name: 'n', parentId: 'p', content: 'x' })).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(sent.length).toBe(1);
  });
});

describe('a token Google refuses', () => {
  const REFUSED = 'Google refused the access token (HTTP 401): sign in to the @lf/google-drive credential again. Signing in again forgets every grant kept for it, so grant each item again in a run (write drive-[:Grants]-> { Id: "…" }).';

  it('Drive and Sheets both report the credential refused, so the host can sign in again', async () => {
    const drive = new GoogleDriveClient({ accessToken: async () => 't', fetch: scripted([json(401, { error: { code: 401 } })]).fetch });
    await expect(drive.getFile({ fileId: 'f' })).rejects.toMatchObject({ name: 'CredentialRefusedError', message: REFUSED });
    const sheets = new GoogleSheetsApiClient({ accessToken: async () => 't', fetch: scripted([json(401, { error: { code: 401 } })]).fetch });
    await expect(sheets.createSpreadsheet({ title: 'Report' })).rejects.toMatchObject({ name: 'CredentialRefusedError', message: REFUSED });
  });
});
