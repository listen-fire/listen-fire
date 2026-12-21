// Lives here, not in modules/google-drive, because it reads this repository's git history and that
// folder must stand alone once it moves to a repository of its own.
//
// The merged module shows every record type, edge and field the two old
// modules showed, and nothing else but the grants (a `Grants` collection of
// `Grant` records, added with the grant write). The old Drive and Sheets adapters are read
// from git as they were before the merge, built over the same grants and the
// same spreadsheet, and walked from the root the way a catalog walks a module:
// the entry points, then every node `edgesFrom` hands a path to, then
// `describe` of every type met. The merged adapter is walked the same way.
//
// The old Drive client imports googleapis and the old Sheets client
// exponential-backoff at load. Neither is called by a walk (Drive's surface is
// static; Sheets' client is the stub below), and neither is a dependency of
// this package any more, so both are stood in for.

import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import type { ModuleKv } from 'module-kit';
import type { EdgesFromResult } from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';

import { META_RECORD_TYPE, makeMetaPosition } from 'movement-engine/public/catalog';
import { GoogleDriveAdapter } from '@listen-fire/google-drive/adapter';

jest.mock('googleapis', () => ({ google: {} }), { virtual: true });
jest.mock('exponential-backoff', () => ({ backOff: () => Promise.reject(new Error('not called by a walk')) }), { virtual: true });

/** The commit before the merge: both old modules whole. */
const BEFORE_MERGE = '294715d5e1d1c160a2110a9e02a0f4817de97a8f';
const REPO = join(__dirname, '../../..');

const FOLDER_MIME = 'application/vnd.google-apps.folder';
const SPREADSHEET_MIME = 'application/vnd.google-apps.spreadsheet';

const grants: ModuleKv = {
  get: async () => undefined,
  set: async () => undefined,
  delete: async () => undefined,
  compareAndSet: async () => false,
  list: async (prefix) =>
    [
      { key: 'granted/fold-briefs', value: { mimeType: FOLDER_MIME, name: 'Briefs' } },
      { key: 'granted/doc-template', value: { mimeType: 'application/vnd.google-apps.document', name: 'Brief template' } },
      { key: 'granted/ss-1', value: { mimeType: SPREADSHEET_MIME, name: 'Pipeline Sheet' } },
    ].filter((entry) => entry.key.startsWith(prefix)),
};

/** The one sentence the plain tab's description has gained since the merge: a text is stored as the text it is. */
const TAB_TEXT_ADDED = ' A text is stored as the text it is: a value starting with `=` is not a formula, and a date written as text stays text.';
/** And the one flag File's `Copies` edge has gained: Drive has no read of a file's copies, so the edge says it is write only. */
// The descriptors are kept as JSON text, so the flag is matched as that text reads once more encoded.
const COPIES_WRITE_ONLY = ['\\"writable\\":true,\\"readable\\":false}', '\\"writable\\":true}'] as const;
const withoutTabText = <T>(descriptor: T): T =>
  JSON.parse(JSON.stringify(descriptor).split(TAB_TEXT_ADDED).join('').split(COPIES_WRITE_ONLY[0]).join(COPIES_WRITE_ONLY[1]));

const quiet = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

/** One spreadsheet with a table, a plain tab and a named cell: every kind of
 *  leaf Sheets shows. Only the calls a walk makes. */
const sheetsClient = {
  listTables: async () => [
    {
      tableId: 'tbl-1',
      name: 'Companies',
      sheetId: 0,
      sheetName: 'Companies',
      range: { startRowIndex: 0, endRowIndex: 3, startColumnIndex: 0, endColumnIndex: 2 },
      columns: [
        { columnIndex: 0, columnName: 'Name', columnType: 'TEXT' },
        { columnIndex: 1, columnName: 'Raised', columnType: 'CURRENCY' },
      ],
    },
  ],
  listSheets: async () => [
    { sheetId: 0, title: 'Companies' },
    { sheetId: 7, title: 'Notes' },
  ],
  listNamedRanges: async () => [
    { namedRangeId: 'nr-1', name: 'FX_Rate', range: { sheetId: 7, startRowIndex: 0, endRowIndex: 1, startColumnIndex: 0, endColumnIndex: 1 } },
  ],
  getSheetLayout: async () => ({ headers: ['Date', 'Note'], columnCount: 26 }),
  getTableColumns: async () => [
    { columnIndex: 0, columnName: 'Name', columnType: 'TEXT' },
    { columnIndex: 1, columnName: 'Raised', columnType: 'CURRENCY' },
  ],
};

interface Walkable {
  listEntryPoints(): Promise<SchemaEntryPoint[]>;
  describe(typeRef: string): Promise<SchemaTypeDescriptor | null>;
  edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null>;
}

/** What a catalog shows of an adapter: its entry points, the root's edges,
 *  and every type it reaches, each by its descriptor. */
interface Surface {
  entries: string[];
  rootEdges: string[];
  types: Map<string, string>;
}

async function surfaceOf(adapter: Walkable, adapterType: string): Promise<Surface> {
  const entries = (await adapter.listEntryPoints()).map((e) => JSON.stringify(e));
  const types = new Map<string, string>();
  const seen = new Set<string>();
  let rootEdges: string[] = [];
  const queue: Array<{ position: SourcePosition; depth: number }> = [{ position: makeMetaPosition(adapterType), depth: 0 }];
  while (queue.length > 0) {
    const { position, depth } = queue.shift()!;
    const key = `${position.recordType}|${position.identity.kind === 'stable' ? position.identity.recordId : ''}`;
    if (seen.has(key) || depth > 4) continue;
    seen.add(key);
    const hop = await adapter.edgesFrom(position);
    if (hop === null) continue;
    if (position.recordType === META_RECORD_TYPE) rootEdges = hop.descriptor.references.map((r) => JSON.stringify(r));
    else types.set(hop.descriptor.typeId, JSON.stringify(hop.descriptor));
    for (const next of Object.values(hop.targetPositions ?? {})) queue.push({ position: next, depth: depth + 1 });
  }
  for (const typeId of [...types.keys()]) {
    const described = await adapter.describe(typeId);
    if (described !== null) types.set(`describe:${typeId}`, JSON.stringify(described));
  }
  return { entries, rootEdges, types };
}

/** The old modules' sources, as they were before the merge. */
function oldSources(into: string): void {
  for (const module of ['google-drive', 'google-sheets']) {
    const dir = join(into, module);
    mkdirSync(dir, { recursive: true });
    const files = execFileSync('git', ['-C', REPO, 'ls-tree', '--name-only', `${BEFORE_MERGE}:modules/${module}`], { encoding: 'utf8' })
      .split('\n')
      .filter((name) => name.endsWith('.ts') && name !== 'index.ts');
    for (const file of files) {
      writeFileSync(join(dir, file), execFileSync('git', ['-C', REPO, 'show', `${BEFORE_MERGE}:modules/${module}/${file}`]));
    }
  }
}

// Two departures from the old Sheets surface, both so a cell read checks
// wherever a program reaches it: unpositioned, the types a spreadsheet's cell
// edges land on are listed with no promise, so they are described; positioned,
// the cell entries are named as the spreadsheet's own edges (`Cells`,
// `Named Cells`) and readable, as the positioned walk already published them.
const CELL_TYPES_LISTED = ['Cell', 'Named cell'].map((typeId) => JSON.stringify({ typeId, displayName: typeId, writable: false, readable: false }));

function parsed(json: string): unknown {
  return JSON.parse(json);
}

function cellsNamedAsEdges(entry: unknown): unknown {
  if (typeof entry !== 'object' || entry === null) return entry;
  const typeId: unknown = Reflect.get(entry, 'typeId');
  if (typeId === 'Cell') return { ...entry, collectionName: 'Cells', readable: true, capability: { filter: 'native', supportsLimit: false } };
  if (typeId === 'Named cell') return { ...entry, collectionName: 'Named Cells', readable: true };
  return entry;
}

/** A descriptor with what the cell read changed since the merge taken out:
 *  the words on the Cell, Named cell and Spreadsheet types and on a
 *  spreadsheet's `Cells` edge, which now spell a WHERE as the language does,
 *  and `IN` among the operators the Cell field declares. */
function cellReadAsBefore(json: string | undefined): unknown {
  if (json === undefined) return undefined;
  const descriptor: unknown = JSON.parse(json);
  if (typeof descriptor !== 'object' || descriptor === null) return descriptor;
  const words = (item: unknown): Record<string, unknown> =>
    typeof item === 'object' && item !== null ? Object.fromEntries(Object.entries(item).filter(([key]) => key !== 'description')) : {};
  const typeId: unknown = Reflect.get(descriptor, 'typeId');
  const fields: unknown = Reflect.get(descriptor, 'fields');
  const references: unknown = Reflect.get(descriptor, 'references');
  if (typeId === 'Cell' && Array.isArray(fields)) {
    return {
      ...words(descriptor),
      fields: fields.map((field: unknown) => (Reflect.get(Object(field), 'fieldId') === 'Cell' ? { ...words(field), capability: { filterOperators: ['eq'] } } : field)),
    };
  }
  const own = typeId === 'Named cell' || typeId === 'Spreadsheet' ? words(descriptor) : descriptor;
  if (Array.isArray(references)) {
    return { ...own, references: references.map((r: unknown) => (Reflect.get(Object(r), 'fieldId') === 'cells' ? words(r) : r)) };
  }
  return own;
}

describe('the merged module against the two old ones', () => {
  let old: string;
  beforeAll(() => {
    old = mkdtempSync(join(__dirname, '.old-'));
    oldSources(old);
  });
  afterAll(() => rmSync(old, { recursive: true, force: true }));

  function oldAdapters(spreadsheet?: string): { drive: Walkable; sheets: Walkable } {
    /* eslint-disable @typescript-eslint/no-require-imports */
    const { GoogleDriveAdapter: OldDrive } = require(join(old, 'google-drive/adapter.ts'));
    const { GoogleSheetsAdapter: OldSheets } = require(join(old, 'google-sheets/adapter.ts'));
    /* eslint-enable @typescript-eslint/no-require-imports */
    const unreachable = async () => {
      throw new Error('a walk of Drive calls no client');
    };
    return {
      drive: new OldDrive({ client: unreachable, kv: grants, readFile: unreachable, log: quiet }),
      sheets: new OldSheets({ client: async () => sheetsClient, kv: grants, log: quiet, tenant: 't', ...(spreadsheet !== undefined ? { spreadsheet } : {}) }),
    };
  }

  function merged(spreadsheet?: string): GoogleDriveAdapter {
    return new GoogleDriveAdapter({
      driveClient: async () => {
        throw new Error('a walk of Drive calls no client');
      },
      sheetsClient: async () => sheetsClient as never,
      kv: grants,
      files: { read: () => { throw new Error('nothing is read from the file store here'); } },
      readFile: async () => {
        throw new Error('a walk reads no file');
      },
      log: quiet,
      tenant: 't',
      ...(spreadsheet !== undefined ? { spreadsheet } : {}),
    });
  }

  it('unpositioned: every entry, root edge, type, edge and field of both, the grants, and nothing else', async () => {
    const { drive, sheets } = oldAdapters();
    const before = [await surfaceOf(drive, 'google_drive'), await surfaceOf(sheets, 'google_sheets')];
    const after = await surfaceOf(merged(), 'google_drive');

    const isGrant = (json: string) => JSON.parse(json).typeId === 'Grant' || JSON.parse(json).targetTypeId === 'Grant';
    expect(after.entries.filter((e) => !isGrant(e)).map(parsed)).toEqual([...before[0].entries, ...before[1].entries, ...CELL_TYPES_LISTED].map(parsed));
    expect(after.entries.filter(isGrant).map((e) => JSON.parse(e).collectionName)).toEqual(['Grants']);
    expect(after.rootEdges.filter((e) => !isGrant(e))).toEqual([...before[0].rootEdges, ...before[1].rootEdges]);
    expect(after.rootEdges.filter(isGrant).map((e) => JSON.parse(e).name)).toEqual(['Grants']);
    const union = new Map([...before[0].types, ...before[1].types]);
    expect(before[0].types.size + before[1].types.size).toBe(union.size);
    expect([...after.types.keys()].sort()).toEqual([...union.keys(), 'Grant', 'describe:Grant'].sort());
    for (const [typeId, descriptor] of union) {
      expect([typeId, cellReadAsBefore(withoutTabText(after.types.get(typeId)))]).toEqual([typeId, cellReadAsBefore(descriptor)]);
    }
    // The walk met every kind of node both modules have.
    expect([...after.types.keys()].filter((k) => !k.startsWith('describe:')).sort()).toEqual(
      ['Cell', 'Companies (table)', 'FX_Rate (cell)', 'File', 'Folder', 'Grant', 'Named cell', 'Notes (sheet)', 'Spreadsheet'].sort(),
    );
  });

  it('positioned at a spreadsheet: what the Sheets module showed there, and nothing of Drive', async () => {
    const { sheets } = oldAdapters('Pipeline Sheet');
    const before = await surfaceOf(sheets, 'google_sheets');
    const after = await surfaceOf(merged('Pipeline Sheet'), 'google_drive');

    expect(after.entries.map(parsed)).toEqual(before.entries.map(parsed).map(cellsNamedAsEdges));
    const edgesAsBefore = (edges: string[]) => edges.map((edge) => cellReadAsBefore(JSON.stringify({ typeId: 'root', references: [JSON.parse(edge)] })));
    expect(edgesAsBefore(after.rootEdges)).toEqual(edgesAsBefore(before.rootEdges));
    const asBefore = (types: [string, string][]) => types.map(([typeId, json]) => [typeId, cellReadAsBefore(json)]);
    expect(asBefore(withoutTabText([...after.types.entries()].sort()))).toEqual(asBefore([...before.types.entries()].sort()));
  });
});
