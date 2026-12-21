// What a Sheets write that fails is reported as, through the real client over a
// scripted Google: the same one rule as Drive's. A 4xx other than 408: not
// applied. A 408, a 5xx, a cut connection, or a 2xx whose answer cannot be
// used: may have applied, sent once, naming the spreadsheet. A spreadsheet
// made and then not kept, or not shared with the team, is named by its id.

import type { ModuleLog } from 'module-kit';
import type { WriteInput } from 'movement-engine/public/adapter';

import { refusingKv } from 'module-kit';
import { memoryKv } from 'module-kit/embed';
import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
import { GoogleSheetsAdapter } from '../sheets/adapter';
import { GoogleSheetsApiClient } from '../sheets/api_client';

const quiet: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function scripted(answers: Array<() => Response>): { sent: string[]; fetch: typeof fetch } {
  const sent: string[] = [];
  const left = [...answers];
  return {
    sent,
    fetch: async (url, init) => {
      sent.push(`${init?.method ?? 'GET'} ${String(url)}`);
      const answer = left.shift();
      if (answer === undefined) throw new Error(`no answer scripted for ${init?.method ?? 'GET'} ${String(url)}`);
      return answer();
    },
  };
}

const json = (payload: unknown, status = 200) => (): Response => Response.json(payload, { status });
const client = (fetch: typeof globalThis.fetch) => new GoogleSheetsApiClient({ accessToken: async () => 't', fetch, baseUrl: 'https://sheets.test', retry: { sleep: async () => {} } });

const table = json({
  sheets: [
    {
      properties: { sheetId: 0, title: 'Leads' },
      tables: [{ tableId: 't1', name: 'Companies', range: { startRowIndex: 0, endRowIndex: 5, startColumnIndex: 0, endColumnIndex: 2 }, columnProperties: [{ columnIndex: 0, columnName: 'Name', columnType: 'TEXT' }] }],
    },
  ],
});
const tab = json({ sheets: [{ properties: { sheetId: 0, title: 'Leads' } }] });
const header = json({ values: [['Name']] });
const values = [{ columnIndex: 0, value: 'Acme', columnType: 'TEXT' }];

/** Each Sheets write: the reads before its one write request, the write, whether it reads its answer, and the name its failure gives it. */
const WRITES: Array<{ what: string; reads: Array<() => Response>; run: (c: GoogleSheetsApiClient) => Promise<unknown>; readsAnswer: boolean; names: RegExp }> = [
  { what: 'a spreadsheet create', reads: [], run: (c) => c.createSpreadsheet({ title: 'Report' }), readsAnswer: true, names: /^Google Sheets: creating the spreadsheet 'Report' may have made the spreadsheet: .+\. Look in Google Drive before running again\.$/ },
  {
    what: 'a named cell',
    reads: [],
    run: (c) => c.addNamedRange({ spreadsheetId: 'ss', name: 'Total', range: { sheetId: 0, rowIndex: 0, columnIndex: 0 } }),
    readsAnswer: true,
    names: /^Google Sheets: naming the cell 'Total' may have named the cell: .+\. Look at the spreadsheet ss before running again\.$/,
  },
  {
    what: "a named cell's value",
    reads: [json({ namedRanges: [{ namedRangeId: 'nr1', name: 'Total', range: { sheetId: 0, startRowIndex: 0, startColumnIndex: 0 } }] })],
    run: (c) => c.setNamedRangeValue({ spreadsheetId: 'ss', namedRangeId: 'nr1', value: 'x' }),
    readsAnswer: false,
    names: /^Google Sheets: writing the named cell nr1 may have written its value: .+\. Look at the spreadsheet ss before running again\.$/,
  },
  {
    what: 'a cell',
    reads: [],
    run: (c) => c.setCellValue({ spreadsheetId: 'ss', sheetId: 0, rowIndex: 0, columnIndex: 0, value: 'x' }),
    readsAnswer: false,
    names: /^Google Sheets: writing a cell may have written its value: .+\. Look at the spreadsheet ss before running again\.$/,
  },
  {
    what: 'a tab row',
    reads: [tab, tab, header],
    run: (c) => c.addRow({ spreadsheetId: 'ss', sheetId: 0, row: { Name: 'Acme' } }),
    readsAnswer: false,
    names: /^Google Sheets: appending a row to a tab may have appended the row: .+\. Look at the spreadsheet ss before running again\.$/,
  },
  {
    what: 'a table row',
    reads: [table],
    run: (c) => c.addTableRow({ spreadsheetId: 'ss', tableId: 't1', valuesByColumn: values }),
    readsAnswer: false,
    names: /^Google Sheets: adding a row to a table may have added the row: .+\. Look at the spreadsheet ss before running again\.$/,
  },
  {
    what: 'a table row overwrite',
    reads: [table],
    run: (c) => c.updateTableRow({ spreadsheetId: 'ss', tableId: 't1', rowNumber: 3, valuesByColumn: values }),
    readsAnswer: false,
    names: /^Google Sheets: writing row 3 of a table may have written the row: .+\. Look at the spreadsheet ss before running again\.$/,
  },
];

const cut = (): Response => {
  throw new TypeError('fetch failed: the connection was reset');
};

describe.each(WRITES)('$what that fails', ({ reads, run, readsAnswer, names }) => {
  it.each([
    ['400', json({ error: { code: 400, message: 'Invalid' } }, 400)],
    ['403', json({ error: { code: 403, message: 'Forbidden' } }, 403)],
    ['404', json({ error: { code: 404, message: 'Requested entity was not found.' } }, 404)],
    ['409', json({ error: { code: 409, message: 'Aborted' } }, 409)],
  ])('is not applied when Google refuses it with a %s', async (_what, refused) => {
    const { sent, fetch } = scripted([...reads, refused]);
    const failed = run(client(fetch));
    await expect(failed).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(sent.filter((r) => r.startsWith('POST'))).toHaveLength(1);
  });

  it('passes on a token Google refuses (401), for the host to sign in again, and is sent once', async () => {
    const { sent, fetch } = scripted([...reads, json({ error: { code: 401, message: 'Invalid Credentials' } }, 401)]);
    await expect(run(client(fetch))).rejects.toBeInstanceOf(CredentialRefusedError);
    expect(sent.filter((r) => r.startsWith('POST'))).toHaveLength(1);
  });

  it('is not applied after four sends when Google answers 429 every time: nothing was processed', async () => {
    const tooMany = json({ error: { code: 429, message: 'Rate Limit Exceeded' } }, 429);
    const { sent, fetch } = scripted([...reads, tooMany, tooMany, tooMany, tooMany]);
    await expect(run(client(fetch))).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(sent.filter((r) => r.startsWith('POST'))).toHaveLength(4);
  });

  const failures: Array<[string, () => Response]> = [
    ['a 408', json({ error: { code: 408, message: 'Request Timeout' } }, 408)],
    ['a 500', json({ error: { code: 500, message: 'Backend Error' } }, 500)],
    ['a cut connection', cut],
  ];
  const unusable: Array<[string, () => Response]> = [
    ['an answer that is not JSON', () => new Response('ok', { status: 200 })],
    ['an answer with no id', json({})],
  ];
  it.each([...failures, ...(readsAnswer ? unusable : [])])('may have applied, by name, on %s, and is sent once', async (_what, failing) => {
    const { sent, fetch } = scripted([...reads, failing]);
    const failed = run(client(fetch));
    await expect(failed).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(failed).rejects.toThrow(names);
    expect(sent.filter((r) => r.startsWith('POST'))).toHaveLength(1);
  });
});

describe('a spreadsheet made and then not kept', () => {
  it('may have applied, naming the spreadsheet that exists, when keeping its grant fails', async () => {
    const { fetch } = scripted([json({ spreadsheetId: 'ss-new' })]);
    const adapter = new GoogleSheetsAdapter({ client: async () => client(fetch), kv: { ...refusingKv('the store is down'), get: async () => undefined }, log: quiet, tenant: 't' });
    const failed = adapter.createRecord({ recordType: 'Spreadsheet', fields: { Title: 'Report' }, mutationContext: {} as never } as WriteInput);
    await expect(failed).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(failed).rejects.toThrow("Google Sheets: creating the spreadsheet 'Report' made the spreadsheet ss-new, but the store is down. Look in Google Drive before running again.");
  });
});

describe('a spreadsheet made and then not shared with the team', () => {
  const team = ['ann@example.com', 'bo@example.com'];
  const made = json({ spreadsheetId: 'ss-new' });
  const create = async (answers: Array<() => Response>, emails: unknown = team) => {
    const kv = memoryKv();
    await kv.set('team/emails', emails);
    const { sent, fetch } = scripted(answers);
    const adapter = new GoogleSheetsAdapter({ client: async () => new GoogleSheetsApiClient({ accessToken: async () => 't', fetch, baseUrl: 'https://sheets.test', retry: { sleep: async () => {} } }), kv, log: quiet, tenant: 't' });
    const result = adapter.createRecord({ recordType: 'Spreadsheet', fields: { Title: 'Report' }, mutationContext: {} as never } as WriteInput);
    return { result, sent, shares: () => sent.filter((r) => r.includes('/permissions')) };
  };

  it('is made and shared with every address in the team, and the write succeeds', async () => {
    const { result, shares } = await create([made, json({}), json({})]);
    await expect(result).resolves.toMatchObject({ externalId: 'ss-new' });
    expect(shares()).toHaveLength(2);
  });

  it.each([
    ['403', json({ error: { code: 403, message: 'The user does not have sufficient permissions' } }, 403)],
    ['500', json({ error: { code: 500, message: 'Backend Error' } }, 500)],
    [
      'a cut connection',
      (): Response => {
        throw new TypeError('fetch failed: the connection was reset');
      },
    ],
  ])('may have applied, naming the spreadsheet and who it was not shared with, when the share answers %s; the next address is not tried', async (_what, failing) => {
    const { result, shares } = await create([made, failing]);
    await expect(result).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(result).rejects.toThrow(/^Google Sheets: creating the spreadsheet 'Report' made the spreadsheet ss-new, but sharing it with ann@example\.com failed or may not have happened: .+\. Look in Google Drive before running again\.$/);
    expect(shares()).toHaveLength(1);
  });

  it('fails by name before anything is made when a team address is not one', async () => {
    const { result, sent } = await create([], ['ann@example.com', 'bo.example.com']);
    await expect(result).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(result).rejects.toThrow('Google Sheets: the team email "bo.example.com" is not an email address, so the spreadsheet was not made. Fix the team\'s emails and run again.');
    expect(sent).toEqual([]);
  });

  it('fails before anything is made when the team emails are not a list', async () => {
    const { result, sent } = await create([], 'ann@example.com');
    await expect(result).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(sent).toEqual([]);
  });
});
