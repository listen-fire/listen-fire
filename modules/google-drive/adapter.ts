// The Google Drive adapter: two halves over one Google sign in and one grants
// store, answered as one adapter. Drive's half (drive/) reads and creates
// folders and files; Sheets' half (sheets/) reads and writes the spreadsheets
// and the tables, tabs and cells under them. Their record types share no name
// (`Folder` and `File` against `Spreadsheet`, `Cell`, `Named cell` and the
// spreadsheet's own leaves, each named with a suffix such as `(table)`), so
// every method routes by the record type it is asked about. Only the root is
// shared: unpositioned, it carries both halves' collections; positioned at a
// spreadsheet (the `spreadsheet:` argument), it is that spreadsheet, as it was
// for the Sheets module.

import type { ModuleKv, ModuleLog } from 'module-kit';
import type {
  DeleteInput,
  DeleteResult,
  EdgesFromResult,
  FileRef,
  GetFieldValueInput,
  GetRelatedInput,
  ReadInput,
  RelatedResult,
  ResolveEntityInput,
  ResolveEntityResult,
  UpdateInput,
  UpdateResult,
  WriteInput,
  WriteResult,
} from 'movement-engine/public/adapter';
import type { ResolvedFileSource } from 'module-kit/define';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';
import type { GoogleDriveClientSource } from './drive/adapter';
import type { HandedFileStreams, ReadHandedFile } from './drive/write';
import type { GoogleSheetsClientSource } from './sheets/adapter';

import { META_RECORD_TYPE } from 'movement-engine/public/catalog';
import { BaseAdapter } from 'module-kit/adapter/base';
import { naturalName } from 'module-kit/adapter/name_resolution';
import { GoogleDriveFilesAdapter } from './drive/adapter';
import { DRIVE_FILES_COLLECTION, DRIVE_FOLDERS_COLLECTION, DRIVE_GRANTS_COLLECTION } from './drive/schema_catalog';
import { GOOGLE_DRIVE_ADAPTER_TYPE, structuredIdFor } from './drive/types';
import { GOOGLE_DRIVE_MANIFEST } from './manifest';
import { GoogleSheetsAdapter } from './sheets/adapter';

export type { GoogleDriveClientSource } from './drive/adapter';
export type { GoogleSheetsClientSource } from './sheets/adapter';

/** Whether a record type is one of Drive's own (`Folder`, `File`). */
const isDriveType = (recordType: string | null | undefined): boolean =>
  recordType !== null && recordType !== undefined && structuredIdFor(recordType) !== undefined;

/** The root's edges Drive answers: its collections, by either the
 *  collection's name or the type's (`Folders` or `Folder`). */
const isDriveRootEdge = (fieldId: string): boolean => {
  const name = naturalName(fieldId);
  return name === DRIVE_FOLDERS_COLLECTION || name === DRIVE_FILES_COLLECTION || name === DRIVE_GRANTS_COLLECTION || isDriveType(name);
};

export class GoogleDriveAdapter extends BaseAdapter {
  readonly adapterType = GOOGLE_DRIVE_ADAPTER_TYPE;
  /** Sheets' half walks its spreadsheets one call each, so a full surface
   *  describe is refused and the author walks in instead. */
  readonly walksContainers = true;
  readonly supportedTriggers = GOOGLE_DRIVE_MANIFEST.supportedTriggers;
  /** No synthetic event positions — unstable positions never resolve here. */
  readonly webhookEventTypeId = undefined;

  private readonly files: GoogleDriveFilesAdapter;
  private readonly sheets: GoogleSheetsAdapter;

  constructor(input: {
    driveClient: GoogleDriveClientSource;
    sheetsClient: GoogleSheetsClientSource;
    kv: ModuleKv;
    readFile: ReadHandedFile;
    files: HandedFileStreams;
    log: ModuleLog;
    tenant: string;
    spreadsheet?: string;
  }) {
    super();
    this.files = new GoogleDriveFilesAdapter({ client: input.driveClient, kv: input.kv, readFile: input.readFile, files: input.files, log: input.log });
    this.sheets = new GoogleSheetsAdapter({
      client: input.sheetsClient,
      kv: input.kv,
      log: input.log,
      tenant: input.tenant,
      ...(input.spreadsheet !== undefined ? { spreadsheet: input.spreadsheet } : {}),
    });
  }

  /** Whether the instance stands at a spreadsheet: then the root is it. */
  private async positioned(): Promise<boolean> {
    return (await this.sheets.entrySpreadsheetId()) !== undefined;
  }

  // ── 1. Schema introspection ────────────────────────────────────────────

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    if (await this.positioned()) return this.sheets.listEntryPoints();
    return [...(await this.files.listEntryPoints()), ...(await this.sheets.listEntryPoints())];
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    return isDriveType(typeRef) ? this.files.describe(typeRef) : this.sheets.describe(typeRef);
  }

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    if (position.recordType !== META_RECORD_TYPE) {
      return isDriveType(position.recordType) ? this.files.edgesFrom(position) : this.sheets.edgesFrom(position);
    }
    if (await this.positioned()) return this.sheets.edgesFrom(position);
    const [drive, sheets] = await Promise.all([this.files.edgesFrom(position), this.sheets.edgesFrom(position)]);
    if (drive === null || sheets === null) return drive ?? sheets;
    return {
      descriptor: {
        ...drive.descriptor,
        description:
          'The Drive items and spreadsheets this connection has been granted. Nothing else in the ' +
          'account is visible — grant an item by writing it to `Grants` (or through the Google ' +
          'picker where a host offers it), or create it through this connection. Create inside a ' +
          'folder via its `Folders` / `Files` ' +
          'edges; create a spreadsheet along `Spreadsheet`.',
        references: [...drive.descriptor.references, ...sheets.descriptor.references],
      },
      targetPositions: { ...drive.targetPositions, ...sheets.targetPositions },
      targetNodes: { ...drive.targetNodes, ...sheets.targetNodes },
    };
  }

  // ── 2. Entity resolution ───────────────────────────────────────────────

  async resolveEntity(input: ResolveEntityInput): Promise<ResolveEntityResult> {
    return isDriveType(input.recordType) ? this.files.resolveEntity(input) : this.sheets.resolveEntity(input);
  }

  // ── 3/4. Reads ─────────────────────────────────────────────────────────

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.position.recordType === META_RECORD_TYPE) {
      if (isDriveRootEdge(input.fieldId) && !(await this.positioned())) return this.files.getRelated(input);
      return this.sheets.getRelated(input);
    }
    return isDriveType(input.position.recordType) ? this.files.getRelated(input) : this.sheets.getRelated(input);
  }

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    return isDriveType(input.position.recordType) ? this.files.getFieldValue(input) : this.sheets.getFieldValue(input);
  }

  /** Only Drive's files carry bytes. */
  async resolveFileRef(input: { ref: FileRef }): Promise<ResolvedFileSource> {
    return this.files.resolveFileRef(input);
  }

  // ── 5. Writes ──────────────────────────────────────────────────────────

  async createRecord(input: WriteInput): Promise<WriteResult> {
    return isDriveType(input.recordType) ? this.files.createRecord(input) : this.sheets.createRecord(input);
  }

  async updateRecord(input: UpdateInput): Promise<UpdateResult> {
    return isDriveType(input.recordType) ? this.files.updateRecord(input) : this.sheets.updateRecord(input);
  }

  async deleteRecord(input: DeleteInput): Promise<DeleteResult> {
    return isDriveType(input.recordType) ? this.files.deleteRecord(input) : this.sheets.deleteRecord(input);
  }

  /** A Drive folder or file is never updated, so there is nothing to read
   *  back; a Sheets record reads as before. */
  async readRecord(input: ReadInput): Promise<Record<string, unknown> | null> {
    return isDriveType(input.recordType) ? null : this.sheets.readRecord(input);
  }
}
