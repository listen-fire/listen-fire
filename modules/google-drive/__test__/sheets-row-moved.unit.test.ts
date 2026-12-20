// A `unique by` overwrite writes to the row number found a moment before.
// Sheets has no write that holds only if the row is unchanged, so an edit in
// between can move the row; what can be refused is a row number that is no
// longer a data row of the table. Every test gives the client a fixed list of
// answers, so a write that is sent when it should not be fails by name.

import { WriteMayHaveAppliedError } from 'module-kit';

import { GoogleSheetsApiClient } from '../sheets/api_client';

interface Sent {
  method: string;
  url: URL;
}

function scripted(answers: Array<Response | Error>): { sent: Sent[]; fetch: typeof fetch } {
  const sent: Sent[] = [];
  return {
    sent,
    fetch: async (input, init) => {
      const request = new Request(input as RequestInfo, init);
      sent.push({ method: request.method, url: new URL(request.url) });
      const next = answers.shift();
      if (next === undefined) throw new Error('no answer left');
      if (next instanceof Error) throw next;
      return next;
    },
  };
}

const json = (payload: unknown) => new Response(JSON.stringify(payload), { status: 200, headers: { 'content-type': 'application/json' } });

/** One table whose data rows are sheet rows 2 to `lastRow` (the header is row 1). */
const tableEndingAt = (lastRow: number) =>
  json({
    sheets: [
      {
        properties: { sheetId: 0, title: 'Leads' },
        tables: [{ tableId: 't1', name: 'Companies', range: { startRowIndex: 0, endRowIndex: lastRow, startColumnIndex: 0, endColumnIndex: 2 }, columnProperties: [{ columnIndex: 0, columnName: 'Name', columnType: 'TEXT' }] }],
      },
    ],
  });

const client = (fetch: typeof globalThis.fetch) => new GoogleSheetsApiClient({ accessToken: async () => 't', fetch, baseUrl: 'https://sheets.test' });
const update = (rowNumber: number) => ({ spreadsheetId: 'ss', tableId: 't1', rowNumber, valuesByColumn: [{ columnIndex: 0, value: 'Acme', columnType: 'TEXT' }] });

describe('an overwrite of a row', () => {
  it('is sent when the row is a data row of the table now', async () => {
    const { sent, fetch } = scripted([tableEndingAt(5), json({})]);
    await client(fetch).updateTableRow(update(5));
    expect(sent.map((s) => s.method)).toEqual(['GET', 'POST']);
  });

  it('is refused, with nothing sent, when the table has fewer rows now than the row found', async () => {
    const { sent, fetch } = scripted([tableEndingAt(3)]);
    await expect(client(fetch).updateTableRow(update(5))).rejects.toThrow(
      /Google Sheets: row 5 of the table Companies is not a data row now \(its data rows are 2 to 3\): the table was edited after the row was found, so nothing was written/,
    );
    expect(sent.map((s) => s.method)).toEqual(['GET']);
  });

  it('is refused when the row number is the header row', async () => {
    const { sent, fetch } = scripted([tableEndingAt(3)]);
    await expect(client(fetch).updateTableRow(update(1))).rejects.toThrow(/row 1 of the table Companies is not a data row now/);
    expect(sent).toHaveLength(1);
  });

  it('that times out says it may have been applied, and is not sent again', async () => {
    const timeout = Object.assign(new TypeError('fetch failed'), { cause: { code: 'ETIMEDOUT' } });
    const { sent, fetch } = scripted([tableEndingAt(5), timeout]);
    const failed = client(fetch).updateTableRow(update(2));
    await expect(failed).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(failed).rejects.toThrow(/the write may have been applied, so it was not sent again/);
    expect(sent.map((s) => s.method)).toEqual(['GET', 'POST']);
  });
});
