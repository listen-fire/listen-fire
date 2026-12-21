// Google Drive TG adapter — schema introspection. The surface is the two
// nouns the Drive API itself has — Folder and File — each ONE type that is
// both the read noun and the create form (adapters/CLAUDE.md rules 4/6: the
// old `Drive Document` / `Drive Upload` write forms were duplicates of the
// File concept — `files.create` is the API's single creation endpoint; a
// Google Doc is a file created with the Doc mimeType and imported text).
// There is no per-credential enumeration to do (no API call), so the catalog
// is static.
//
// The graph (rule 0 — the natural shape under the drive.file scope):
//
//   (a File also offers a write-only `Copies` edge back to File: see below)
//   meta ─[Folders ro]→ Folder ─[Folders r/w]→ Folder
//        ├[Files ro]──→ File   ←[Files r/w]───┘
//        └[Grants r/w]→ Grant  (a write grants an id; see describeGrant)
//
// The ROOT collections are the credential's GRANTED items (the Picker is the
// only way an item becomes reachable under drive.file — there is no "root"
// listing), and they are READ-ONLY: every create names a real parent folder,
// so creates live on the folder edges (`write folder-[:Folders]->` /
// `write folder-[:Files]->` — the parent rides `parentLink.externalId`). A
// parentless root create would mint a record the granted-items read could
// never show again — the surface must not claim writes it cannot then
// witness (rule 0's second clause).
//
// A copy is a File written along TWO edges at once — the destination folder's
// `Files` edge and the source file's `Copies` edge — the language's N-parent
// write, so no new field kind is needed to name "the other record":
//   write (folder-[:Files]->, template-[:Copies]->) { Name: "…" }
//
// `Folders`/`Files` are ONE edge each: readable (list children) AND
// creatable (rule 6). Files publish no parent up-hop today — the API offers
// one (`files.get?fields=parents`) but under drive.file the parent may be
// outside the grant; wiring the honest hop is a recorded follow-up
// (plans/2026-07-10-adapter-entry-positions/9_graph_explorer.md).

import type { SchemaEntryPoint, SchemaFieldDescriptor, SchemaTypeDescriptor } from 'movement-engine/public/catalog';

import { META_RECORD_TYPE } from 'movement-engine/public/catalog';
import { DISPLAY_NAME_BY_KIND, structuredIdFor } from './types';

export const DRIVE_FOLDER_TYPE = DISPLAY_NAME_BY_KIND.folder;
export const DRIVE_FILE_TYPE = DISPLAY_NAME_BY_KIND.file;
export const DRIVE_GRANT_TYPE = DISPLAY_NAME_BY_KIND.grant;
export const DRIVE_FOLDERS_COLLECTION = 'Folders';
export const DRIVE_FILES_COLLECTION = 'Files';
export const DRIVE_GRANTS_COLLECTION = 'Grants';
export const DRIVE_FOLDER_EDGES = { folders: 'folders', files: 'files' } as const;
/** The NATURAL names those edges publish — Title Case, the one convention
 *  across every adapter surface. The `fieldId` above stays the adapter's
 *  internal read currency (`getRelated` dispatch); this is what a movement
 *  writes (`folder-[:Files]->`) and what `edgeWriteName` resolves to. */
export const DRIVE_FOLDER_EDGE_NAMES = { folders: 'Folders', files: 'Files' } as const;
/** The edge a file offers for being copied: only ever written, never listed. */
export const DRIVE_FILE_COPIES_EDGE = { fieldId: 'copies', name: 'Copies' } as const;

function field(
  fieldId: string,
  options: {
    displayName: string;
    kind: SchemaFieldDescriptor['kind'];
    required?: boolean;
    readable?: boolean;
    writable?: boolean;
    description?: string;
  },
): SchemaFieldDescriptor {
  return {
    fieldId,
    displayName: options.displayName,
    kind: options.kind,
    cardinality: 'one',
    writable: options.writable ?? true,
    required: options.required ?? false,
    ...(options.readable === false ? { readable: false } : {}),
    description: options.description,
  };
}

function readOnlyField(
  fieldId: string,
  options: { displayName: string; kind: SchemaFieldDescriptor['kind']; description?: string },
): SchemaFieldDescriptor {
  return field(fieldId, { ...options, writable: false });
}

function describeFolder(): SchemaTypeDescriptor {
  return {
    typeId: DRIVE_FOLDER_TYPE,
    displayName: DRIVE_FOLDER_TYPE,
    description:
      'A Google Drive folder. Creating one reuses an existing folder with the ' +
      'same name in the same parent instead of duplicating it. Create folders ' +
      'inside a connected folder (`write folder-[:Folders]-> { … }`).',
    fields: [
      field('name', { displayName: 'Name', kind: 'string', required: true }),
      readOnlyField('id', { displayName: 'Id', kind: 'string' }),
      readOnlyField('url', { displayName: 'Url', kind: 'string' }),
    ],
    references: [
      {
        fieldId: DRIVE_FOLDER_EDGES.folders,
        targetTypeId: DRIVE_FOLDER_TYPE,
        cardinality: 'many',
        direction: 'outgoing',
        name: DRIVE_FOLDER_EDGE_NAMES.folders,
        // One relationship, one edge (rule 6): list the sub-folders AND
        // create one here (`write folder-[:Folders]-> { … }`).
        writable: true,
      },
      {
        fieldId: DRIVE_FOLDER_EDGES.files,
        targetTypeId: DRIVE_FILE_TYPE,
        cardinality: 'many',
        direction: 'outgoing',
        name: DRIVE_FOLDER_EDGE_NAMES.files,
        writable: true,
      },
    ],
    uniquenessConstraints: undefined,
    // Create-only with no addressable record — `unique by` can't be honoured,
    // so reject it at author time rather than silently no-op (matches Sheets).
    // Folder creation dedups by (name, parent) natively instead.
    uniquenessAuthorable: false,
  };
}

function describeFile(): SchemaTypeDescriptor {
  return {
    typeId: DRIVE_FILE_TYPE,
    displayName: DRIVE_FILE_TYPE,
    description:
      'A file in Google Drive. On a create (along a folder\'s `Files` edge), ' +
      'provide EITHER `File` (upload bytes) OR `Content` (text imported as a ' +
      'Google Doc) — not both. `File` reads the content back as bytes. To copy ' +
      'a file you were granted into a folder, write it along both edges: ' +
      '`write (folder-[:Files]->, template-[:Copies]->) { Name: "…" }` ' +
      '(Name optional; Drive names the copy otherwise). The copy is a normal ' +
      'file afterwards.',
    fields: [
      field('name', {
        displayName: 'Name',
        kind: 'string',
        description:
          'The file name. Optional on a create — defaults to the file value\'s own name.',
      }),
      field('file', {
        displayName: 'File',
        kind: 'file',
        description:
          'The file content. On a create: a File-typed value (e.g. FILE(…) or ' +
          'a file read from another system) or inline text uploaded as-is. On ' +
          'a read: the bytes — Docs-native files cannot be fetched this way ' +
          '(export is a recorded follow-up).',
      }),
      field('content', {
        displayName: 'Content',
        kind: 'string',
        readable: false,
        description:
          'Text imported as a Google Doc (the doc body). Write-only — a ' +
          'Doc\'s text cannot be read back through this adapter today. ' +
          'Provide either Content or File, not both.',
      }),
      readOnlyField('id', { displayName: 'Id', kind: 'string' }),
      readOnlyField('mimeType', { displayName: 'Mime Type', kind: 'string' }),
      readOnlyField('url', { displayName: 'Url', kind: 'string' }),
      readOnlyField('size', { displayName: 'Size', kind: 'number' }),
    ],
    references: [
      {
        fieldId: DRIVE_FILE_COPIES_EDGE.fieldId,
        targetTypeId: DRIVE_FILE_TYPE,
        cardinality: 'many',
        direction: 'outgoing',
        name: DRIVE_FILE_COPIES_EDGE.name,
        description:
          'Write-only: a copy of this file. Write along it together with the ' +
          'destination folder\'s `Files` edge: `write (folder-[:Files]->, file-[:Copies]->) { Name: "…" }`.',
        writable: true,
        // Drive has no read of a file's copies: a walk along it would answer nothing.
        readable: false,
      },
    ],
    uniquenessConstraints: undefined,
    uniquenessAuthorable: false,
  };
}

// Under drive.file a token sees only what the user picked or the app made, so
// a grant is the root of every read. A grant is written in a run like any
// record; the write asks Drive first, so only an id this token can see is kept.
function describeGrant(): SchemaTypeDescriptor {
  return {
    typeId: DRIVE_GRANT_TYPE,
    displayName: DRIVE_GRANT_TYPE,
    description:
      'A Drive file or folder this connection reads from. Writing one ' +
      '(`write drive-[:Grants]-> { Id: "…" }`) asks Drive for the id and keeps ' +
      'it only if Google shows it to the Google account and app this connection ' +
      'signed in with (two connections signed in with one account and one app see ' +
      'the same items, and each can grant what the other was shown); a granted folder then ' +
      'reads under `Folders`, a granted file under `Files`, a granted ' +
      'spreadsheet under `Spreadsheet`. Writing an id again reads it again. ' +
      'Deleting a Grant (`delete g`) makes this connection stop reading the item; ' +
      'the item itself is not touched in Drive. Items on a shared drive are not read in this release.',
    fields: [
      field('id', {
        displayName: 'Id',
        kind: 'string',
        required: true,
        description: 'The Drive id of the file or folder (letters, digits, - and _), as in its Drive link.',
      }),
      readOnlyField('name', { displayName: 'Name', kind: 'string' }),
      readOnlyField('mimeType', { displayName: 'Mime Type', kind: 'string' }),
    ],
    references: [],
    uniquenessConstraints: undefined,
    uniquenessAuthorable: false,
    deletable: true,
  };
}

// ── listEntryPoints ────────────────────────────────────────────────────────
// Two entries, both READ-ONLY at the root (the granted items); creation
// lives on the folder edges, where the parent is real.

export async function listEntryPoints(): Promise<SchemaEntryPoint[]> {
  return [
    {
      typeId: DRIVE_FOLDER_TYPE,
      displayName: DRIVE_FOLDER_TYPE,
      description:
        'A Google Drive folder this connection has been granted. Create new ' +
        'folders inside one via its `Folders` edge.',
      writable: false,
      readable: true,
      collectionName: DRIVE_FOLDERS_COLLECTION,
    },
    {
      typeId: DRIVE_FILE_TYPE,
      displayName: DRIVE_FILE_TYPE,
      description:
        'A file in Google Drive (granted at the root; create new files inside ' +
        'a folder via its `Files` edge).',
      writable: false,
      readable: true,
      collectionName: DRIVE_FILES_COLLECTION,
    },
    {
      typeId: DRIVE_GRANT_TYPE,
      displayName: DRIVE_GRANT_TYPE,
      description: 'A Drive file or folder this connection reads from. Write one to grant it.',
      writable: true,
      readable: true,
      collectionName: DRIVE_GRANTS_COLLECTION,
    },
  ];
}

// ── the root ───────────────────────────────────────────────────────────────

/**
 * What a Drive connection IS, and the edges leaving it: the GRANTED items.
 * Under `drive.file` the Picker is the only way something becomes reachable,
 * so there is no "everything in Drive" to offer — and both root edges are
 * READ-ONLY, because every create names a real parent folder and lives on the
 * folder edges instead.
 */
export function rootDescriptor(): SchemaTypeDescriptor {
  return {
    typeId: META_RECORD_TYPE,
    displayName: 'Google Drive',
    description:
      'The Drive items this connection has been granted. Nothing else in the ' +
      'account is visible — grant an item by writing it to `Grants`, or ' +
      'through the Google picker where a host offers it. ' +
      'Create inside a folder via its `Folders` / `Files` edges.',
    fields: [],
    references: [
      {
        fieldId: DRIVE_FOLDERS_COLLECTION,
        targetTypeId: DRIVE_FOLDER_TYPE,
        cardinality: 'many',
        direction: 'outgoing',
        name: DRIVE_FOLDERS_COLLECTION,
        description: 'Folders this connection has been granted.',
        // The host lists a state's keys in the order each was first written, and
        // this hop only filters them: so these arrive in the order they were granted.
        sequenced: 'arrival',
      },
      {
        fieldId: DRIVE_FILES_COLLECTION,
        targetTypeId: DRIVE_FILE_TYPE,
        cardinality: 'many',
        direction: 'outgoing',
        name: DRIVE_FILES_COLLECTION,
        description: 'Files this connection has been granted.',
        // The same keys, in the same order.
        sequenced: 'arrival',
      },
      {
        fieldId: DRIVE_GRANTS_COLLECTION,
        targetTypeId: DRIVE_GRANT_TYPE,
        cardinality: 'many',
        direction: 'outgoing',
        name: DRIVE_GRANTS_COLLECTION,
        description: 'Every file and folder this connection has been granted. Write one to grant it.',
        writable: true,
        sequenced: 'arrival',
      },
    ],
  };
}

// ── describe ───────────────────────────────────────────────────────────────

export async function describe(input: {
  name: string;
}): Promise<SchemaTypeDescriptor | null> {
  // `name` is the pretty type name (a position's recordType / entry typeId);
  // recover the kind from the static name → kind map.
  const kind = structuredIdFor(input.name);
  if (!kind) return null;
  switch (kind) {
    case 'folder':
      return describeFolder();
    case 'file':
      return describeFile();
    case 'grant':
      return describeGrant();
  }
}
