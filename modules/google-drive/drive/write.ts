// Google Drive TG adapter — the write paths plus the reads that support them
// (bridge-only entity resolution, display data). Two create paths, one per
// noun (adapters/CLAUDE.md rule 4 — the old document/upload split was one
// concept; `files.create` is the API's single creation endpoint):
//
//   • folder — `files.create` with the folder mimeType, after a by-name
//              reuse search within the parent.
//   • copy   — a file written along its destination folder's `Files` edge AND
//              the source file's `Copies` edge (`files.copy`).
//   • file   — ONE type, two byte channels, the write choosing by which
//              field arrives: `File` (a FileRef descriptor, or inline
//              text) uploads bytes as-is, a file listen-fire holds streamed
//              from the host's file store; `Content`
//              (a string) imports text as a Google Doc. Exactly one of the
//              two — both or neither is a loud error, never a guess.
//
// Every create names a REAL parent folder (`parentLink.externalId` from the
// enclosing folder edge/action — under drive.file there is no root to write
// into, which is why the root entries are read-only and creates live on the
// folder edges).
//
// Drive is create-only: `updateRecord` / `deleteRecord` throw a clear "not
// supported" error (a created folder/file has no in-place TG mutation path;
// the API's `files.update`/`files.delete` are a recorded capability gap).

import type { ModuleLog } from 'module-kit';
import type { ModuleFileStreams } from 'module-kit/define';
import type { RequestBodySource } from 'module-kit/request_body';
import type { DriveGrants } from '../grants';
import { holdsControlCharacter, shown, type GoogleDriveClient } from './drive_client';
import type {
  DeleteInput,
  DeleteResult,
  FileRef,
  ResolveEntityInput,
  ResolveEntityResult,
  UpdateInput,
  UpdateResult,
  WriteInput,
  WriteResult,
} from 'movement-engine/public/adapter';

import { DOCUMENT_STORE_OWNER } from 'engine-contracts';
import { singleParentLink, writeParentLinks } from 'engine-contracts/adapter';
import { WriteNotAppliedError } from 'module-kit/write_outcome';
import { WriteCall, writing } from '../write_call';
import { DRIVE_FILE_COPIES_EDGE, DRIVE_FOLDER_EDGE_NAMES } from './schema_catalog';
import {
  GOOGLE_DRIVE_ADAPTER_TYPE,
  driveUrl,
  requireStructuredId,
} from './types';

/** The bytes of a file the write was handed at its url. */
export type ReadHandedFile = (ref: FileRef & { url: string }) => Promise<Uint8Array>;

/** How a file listen-fire holds is read: the host's file store, as a stream. */
export type HandedFileStreams = Pick<ModuleFileStreams, 'read'>;

/** What a create hands back for the write's handle. The engine keeps this bag
 *  on the handle keyed by the catalog's field names, so the new record reads
 *  (Id, Name, Url, and a file's Mime Type and Size) like any other. */
function handleData(
  kind: 'folder' | 'file',
  item: { id: string; name: string; mimeType?: string; webViewLink?: string | null; size?: number | null },
): Record<string, unknown> {
  const base = { Id: item.id, Name: item.name, Url: item.webViewLink || driveUrl(item.id, kind) };
  return kind === 'folder' ? base : { ...base, 'Mime Type': item.mimeType ?? null, Size: item.size ?? null };
}

const DRIVE_DOC_MIME = 'application/vnd.google-apps.document';

// ── createRecord — dispatch on type ───────────────────────────────────────────

export async function createRecord(input: {
  client: GoogleDriveClient;
  /** How a `File` value at a url is read. */
  readFile: ReadHandedFile;
  /** How a `File` value listen-fire holds is read. */
  files: HandedFileStreams;
  grants: DriveGrants;
  log: ModuleLog;
  write: WriteInput;
}): Promise<WriteResult> {
  const call = new WriteCall();
  return writing(call, async () => {
    // `recordType` is the pretty type name; recover the write kind from the static
    // name → kind map (an unknown name is drift — a hard throw).
    const kind = requireStructuredId(input.write.recordType, 'createRecord');

    switch (kind) {
      case 'folder':
        return createFolder({ ...input, call });
      case 'file':
        return createFile({ ...input, call });
      case 'grant':
        return createGrant({ ...input, call });
    }
  });
}

/** Drive's ids are letters, digits, `-` and `_`. Anything else is refused
 *  before it reaches a path. */
const DRIVE_ID = /^[A-Za-z0-9_-]+$/;

/** A Grant's Id, or a refusal naming what it must be. */
function grantIdOf(id: unknown): string {
  if (typeof id !== 'string' || !DRIVE_ID.test(id)) {
    const shown = typeof id === 'string' && id.length > 60 ? `${JSON.stringify(id.slice(0, 60))}… (${id.length} characters)` : JSON.stringify(id ?? null);
    const link = typeof id === 'string' && id.includes('/') ? ' Take the id out of a Drive link: it is the part after /d/ or /folders/.' : '';
    throw new Error(`Google Drive: a Grant's Id is a Drive file or folder id: letters, digits, - and _ only; got ${shown}.${link}`);
  }
  return id;
}

/** Grant an item: Drive is asked for it with this connection's token, and it
 *  is kept only if Drive shows it, so a grant never names an item the
 *  connection cannot read. Writing a granted id again keeps what Drive
 *  answers now. */
async function createGrant(input: {
  client: GoogleDriveClient;
  grants: DriveGrants;
  log: ModuleLog;
  write: WriteInput;
  call: WriteCall;
}): Promise<WriteResult> {
  const { client, grants, log, write, call } = input;
  const id = grantIdOf(write.fields.id);
  call.named({ subject: `Google Drive: granting ${id}`, change: 'kept the grant', look: 'Read the Grants before running again.' });
  const item = await client.getFile({ fileId: id });
  if (item === null) {
    throw new Error(`Google Drive cannot grant ${id}: Drive does not show this connection that file or folder, or it is on a shared drive (shared drives are not read in this release). Nothing was granted. A run can grant only an item this app created or one a person picked with Google's picker: create it in a run, or pick it where your host offers the picker.`);
  }
  if (item.trashed === true) {
    throw new Error(`Google Drive cannot grant ${id}: it is in Google's trash. Nothing was granted.`);
  }
  await call.changing(() => grants.grant({ itemId: id, mimeType: item.mimeType, name: item.name }));
  log.info(`[GDrive] Granted ${id} (${item.mimeType})`);
  return {
    adapterType: GOOGLE_DRIVE_ADAPTER_TYPE,
    externalId: id,
    data: { Id: id, Name: item.name, 'Mime Type': item.mimeType },
  };
}

/** Resolve the parent folder id for a write: an edge/child write inherits it
 *  from its lone parent link's externalId (the published path — creates live
 *  on the folder edges); a legacy `parent` field pin is still honoured for
 *  internal callers. Throws when neither is present — under drive.file every
 *  create names a real parent folder. */
function resolveParentId(write: WriteInput): string | undefined {
  const parentLink = singleParentLink(write);
  if (parentLink?.externalId) return parentLink.externalId;
  const parent = write.fields.parent;
  return typeof parent === 'string' && parent.length > 0 ? parent : undefined;
}

/** Create (or reuse) a folder — mirror v3 `executeFolder`, minus the LLM. The
 *  tier-0 linked_object dedup happens in `resolveEntity`; here a tier-1 search
 *  by name within the parent precedes creation, exactly as v3 does. */
async function createFolder(input: {
  client: GoogleDriveClient;
  log: ModuleLog;
  write: WriteInput;
  call: WriteCall;
}): Promise<WriteResult> {
  const { client, log, write, call } = input;
  const folderName = String(write.fields.name ?? write.fields.title ?? 'Untitled');
  const parentId = resolveParentId(write);
  if (!parentId) {
    throw new Error(
      'GoogleDriveAdapter.createFolder: no parent folder — create it along a ' +
        'connected folder\'s edge (write folder-[:Folders]-> { … }).',
    );
  }

  // Tier 1: search by name within parent (tier-0 bridge dedup is resolveEntity).
  const existingId = await client.findFolder({ name: folderName, parentId });
  if (existingId) {
    log.info(`[GDrive] Found existing folder "${folderName}" → ${existingId}`);
    return {
      adapterType: GOOGLE_DRIVE_ADAPTER_TYPE,
      externalId: existingId,
      data: handleData('folder', { id: existingId, name: folderName }),
    };
  }

  const folder = await client.createFolder({ name: folderName, parentId, call });
  log.info(`[GDrive] Created folder "${folderName}" → ${folder.id}`);
  return {
    adapterType: GOOGLE_DRIVE_ADAPTER_TYPE,
    externalId: folder.id,
    data: handleData('folder', { id: folder.id, name: folderName, webViewLink: folder.webViewLink }),
  };
}

/** Create a file — ONE noun, two byte channels (rule 4: the old document/
 *  upload split was presentation, not a type distinction). Which channel is
 *  chosen by which FIELD arrives: `content` (a string) imports text as a
 *  Google Doc; `file` (a File-typed value or inline text) uploads bytes
 *  as-is. Exactly one of the two — both or neither is a loud error, never a
 *  guess (one value must not mean two facts). */
async function createFile(input: {
  client: GoogleDriveClient;
  readFile: ReadHandedFile;
  files: HandedFileStreams;
  log: ModuleLog;
  write: WriteInput;
  call: WriteCall;
}): Promise<WriteResult> {
  const { client, readFile, files, log, write, call } = input;
  const copySource = writeParentLinks(write).find((l) => l.edgeName === DRIVE_FILE_COPIES_EDGE.name);
  if (copySource) return copyFile({ client, log, write, call, sourceId: copySource.externalId });
  const parentId = resolveParentId(write);
  if (!parentId) {
    throw new Error(
      'GoogleDriveAdapter.createRecord(File): no parent folder — create it ' +
        'along a connected folder\'s edge (write folder-[:Files]-> { … }).',
    );
  }

  const hasContent = write.fields.content != null;
  const hasFile = write.fields.file != null;
  if (hasContent && hasFile) {
    throw new Error(
      'GoogleDriveAdapter.createRecord(File): both `Content` and `File` are ' +
        'set — provide exactly one (`Content` imports text as a Google Doc; ' +
        '`File` uploads bytes as-is).',
    );
  }
  if (!hasContent && !hasFile) {
    throw new Error(
      'GoogleDriveAdapter.createRecord(File): neither `Content` nor `File` is ' +
        'set — provide one (`Content` imports text as a Google Doc; `File` ' +
        'uploads bytes as-is).',
    );
  }

  return hasContent
    ? createDocument({ client, log, write, call, parentId })
    : createUpload({ client, readFile, files, log, write, call, parentId });
}

/** Copy a file the app was granted into a folder (`files.copy`). The copy is
 *  created by the app, so it is granted too and reads like any other file.
 *  Drive answers 404 for a source outside the grant; that is said plainly,
 *  still as the refusal it is. */
async function copyFile(input: {
  client: GoogleDriveClient;
  log: ModuleLog;
  write: WriteInput;
  call: WriteCall;
  sourceId: string;
}): Promise<WriteResult> {
  const { client, log, write, call, sourceId } = input;
  const folderLink = writeParentLinks(write).find((l) => l.edgeName === DRIVE_FOLDER_EDGE_NAMES.files);
  const parentId = folderLink?.externalId;
  if (!parentId) {
    throw new Error(
      'GoogleDriveAdapter.createRecord(File): a copy has no parent folder — write it along the ' +
        'destination folder\'s edge too (write (folder-[:Files]->, file-[:Copies]->) { … }).',
    );
  }
  if (write.fields.content != null || write.fields.file != null) {
    throw new Error(
      'GoogleDriveAdapter.createRecord(File): a copy takes its bytes from the source file — ' +
        'drop `Content` / `File` (only `Name` applies).',
    );
  }
  const name = typeof write.fields.name === 'string' && write.fields.name !== '' ? write.fields.name : undefined;
  let copy;
  try {
    copy = await client.copyFile({ fileId: sourceId, name, parentId, call });
  } catch (err) {
    if (err instanceof WriteNotAppliedError && err.status === 404) {
      throw new WriteNotAppliedError(
        `Google Drive cannot copy ${sourceId}: it was not found, or this connection was not granted it ` +
          '(or the destination folder). Pick the file with the Drive picker, or copy a file this connection created.',
        { cause: err, status: 404 },
      );
    }
    throw err;
  }
  log.info(`[GDrive] Copied ${sourceId} → ${copy.id}`);
  return {
    adapterType: GOOGLE_DRIVE_ADAPTER_TYPE,
    externalId: copy.id,
    data: handleData('file', { id: copy.id, name: copy.name, mimeType: copy.mimeType, webViewLink: copy.webViewLink, size: copy.size }),
  };
}

/** The Google-Doc channel: import the PROVIDED text as a Doc (`files.create`
 *  with the Doc mimeType + text/plain media). The body is produced by the TG
 *  body's field mappings (AI() / property reads) — no LLM runs here. */
async function createDocument(input: {
  client: GoogleDriveClient;
  log: ModuleLog;
  write: WriteInput;
  call: WriteCall;
  parentId: string;
}): Promise<WriteResult> {
  const { client, log, write, call, parentId } = input;
  const title = String(write.fields.name ?? write.fields.title ?? 'Document');
  const content = String(write.fields.content);

  const doc = await client.createDocument({ name: title, content, parentId, call });
  log.info(`[GDrive] Created document "${title}" → ${doc.id}`);
  return {
    adapterType: GOOGLE_DRIVE_ADAPTER_TYPE,
    externalId: doc.id,
    data: handleData('file', { id: doc.id, name: title, mimeType: DRIVE_DOC_MIME, webViewLink: doc.webViewLink }),
  };
}

/** The File-typed value the engine delivers for the `File` field — a
 *  `FileRef` descriptor, whose bytes are read at its url or through the host,
 *  with `name` / `contentType` metadata top-level. Inline `content` is the
 *  fallback for text composed in the program body. */
interface FileValue extends FileRef {
  url?: string | null;
  content?: string;
}

function asFileValue(raw: unknown): FileValue | string | null {
  if (typeof raw === 'string') return raw;
  if (!raw || typeof raw !== 'object') return null;
  return raw as FileValue;
}

/** The upload channel: the bytes arrive as the `File` field value (a
 *  FileRef descriptor, or inline text), not
 *  from a context-node resource: in the TG model content is delivered as a
 *  field. */
async function createUpload(input: {
  client: GoogleDriveClient;
  readFile: ReadHandedFile;
  files: HandedFileStreams;
  log: ModuleLog;
  write: WriteInput;
  call: WriteCall;
  parentId: string;
}): Promise<WriteResult> {
  const { client, log, write, call, parentId } = input;
  const fileValue = asFileValue(write.fields.file);
  if (fileValue == null) {
    throw new Error(
      'GoogleDriveAdapter.createRecord(File): the `File` field is empty — map ' +
        'a file value or inline text into it.',
    );
  }

  const name =
    String(write.fields.name ?? '') ||
    (typeof fileValue === 'object' ? fileValue.name : undefined) ||
    'file';
  const resolved = await resolveUploadBody({ fileValue, name, readFile: input.readFile, files: input.files });

  const result = await client.uploadFile({
    name,
    parentId,
    body: resolved.body,
    length: resolved.length,
    mimeType: resolved.contentType,
    call,
  });
  log.info(`[GDrive] Uploaded ${JSON.stringify(name)} → ${result.id}`);
  return {
    adapterType: GOOGLE_DRIVE_ADAPTER_TYPE,
    externalId: result.id,
    data: handleData('file', { id: result.id, name, mimeType: resolved.contentType ?? 'application/octet-stream', webViewLink: result.webViewLink }),
  };
}

/** Whether a file value's bytes are read from the host's file store: every
 *  file a write is handed in a run is stored there first, and one that carries
 *  only a link (a vendor answered a url and nothing else) is read at it. */
function heldByStore(ref: FileValue): boolean {
  if (ref.source === undefined) return false;
  if (typeof ref.url !== 'string' || ref.url === '') return true;
  return 'ownerAdapterType' in ref.source && ref.source.ownerAdapterType === DOCUMENT_STORE_OWNER;
}

function textBody(text: string): { body: Uint8Array; length: number } {
  const body = new TextEncoder().encode(text);
  return { body, length: body.byteLength };
}

/** What a `file` field value is uploaded as: a body that opens again for each
 *  send, its length (declared before it is sent) and its type. A file
 *  listen-fire holds is streamed from the host's file store; a file at a url
 *  is fetched; inline text composed in the program body is sent as it is. */
async function resolveUploadBody(input: {
  fileValue: FileValue | string;
  name: string;
  readFile: ReadHandedFile;
  files: HandedFileStreams;
}): Promise<{ body: RequestBodySource; length: number; contentType: string | undefined }> {
  const contentType = typeof input.fileValue === 'string' ? undefined : (input.fileValue.contentType ?? undefined);
  if (contentType !== undefined && holdsControlCharacter(contentType)) {
    throw new WriteNotAppliedError(`Google Drive cannot upload '${shown(input.name)}': its content type holds a control character, and the type is sent in a header. Nothing was sent.`);
  }
  return uploadBody(input);
}

async function uploadBody(input: {
  fileValue: FileValue | string;
  name: string;
  readFile: ReadHandedFile;
  files: HandedFileStreams;
}): Promise<{ body: RequestBodySource; length: number; contentType: string | undefined }> {
  const { fileValue, files } = input;
  if (typeof fileValue === 'string') {
    return { ...textBody(fileValue), contentType: 'text/plain' };
  }

  if (heldByStore(fileValue)) {
    const { size } = fileValue;
    if (size === undefined || !Number.isSafeInteger(size) || size < 0) {
      throw new WriteNotAppliedError(`Google Drive cannot upload '${shown(input.name)}': the file value carries no length, and the upload declares the file's length before it sends it. Nothing was sent.`);
    }
    return { body: () => files.read(fileValue), length: size, contentType: fileValue.contentType ?? undefined };
  }

  const url = fileValue.url;
  if (typeof url === 'string' && url !== '') {
    const bytes = await input.readFile({ ...fileValue, url });
    return { body: bytes, length: bytes.byteLength, contentType: fileValue.contentType ?? undefined };
  }

  if (typeof fileValue.content === 'string') {
    return { ...textBody(fileValue.content), contentType: fileValue.contentType ?? 'text/plain' };
  }

  throw new Error(
    `GoogleDriveAdapter.createRecord(File): file value "${fileValue.name ?? 'unnamed'}" ` +
      'has no retrievable file and no inline content.',
  );
}

// ── updateRecord / deleteRecord — create-only, so loud throws ──────────────────

export async function updateRecord(_input: { update: UpdateInput }): Promise<UpdateResult> {
  throw new WriteNotAppliedError(
    'Google Drive is create-only — updateRecord is not supported. Folder and ' +
      'File creates have no in-place edit; model a change as a new write instead.',
  );
}

/** A Grant is deleted by forgetting its id: reads of the item then fail as for
 *  one never granted. Nothing is asked of Drive, and the item is not touched
 *  there. Folders and files cannot be deleted. */
export async function deleteRecord(input: { del: DeleteInput; grants: DriveGrants; log: ModuleLog }): Promise<DeleteResult> {
  const { del, grants, log } = input;
  const call = new WriteCall();
  return writing(call, async () => {
    if (requireStructuredId(del.recordType, 'deleteRecord') !== 'grant') {
      throw new Error(
        'Google Drive does not delete folders or files: this adapter creates them only. ' +
          'To stop reading a granted folder or file, delete its Grant (`delete g`, where `g` is `drive-[g:Grants WHERE g.Id == "…"]->`).',
      );
    }
    const id = grantIdOf(del.externalId);
    call.named({ subject: `Google Drive: removing the grant of ${id}`, change: 'removed it', look: 'Read the Grants before running again.' });
    await call.changing(() => grants.revoke(id));
    log.info(`[GDrive] Revoked ${id}`);
    return {};
  });
}

// ── resolveEntity — always empty (Drive is create-only) ────────────────────────
// Drive has no addressable record to update, so we must never surface a
// candidate: a returned candidate routes the engine into `updateRecord`, which
// throws create-only. (The tier-0/tier-1 folder reuse that gives re-delivery its
// idempotency lives in the CREATE path — `createFolder` — where a live parentId
// is available; it does not belong here.) Returning [] keeps Drive honestly
// unlinkable, matching the Sheets exemplar.

export async function resolveEntity(_input: {
  resolve: ResolveEntityInput;
}): Promise<ResolveEntityResult> {
  return { candidates: [] };
}
