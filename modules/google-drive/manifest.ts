// Google Drive's manifest: what the host's catalog, editor, handbook and
// checker read about the adapter, construction-free. Data only, so a host can
// list Google Drive without loading the adapter.

import type { AdapterManifest } from 'movement-engine/public/adapter';

import { GOOGLE_DRIVE_ADAPTER_TYPE } from './drive/types';
import { SPREADSHEET_META_TYPE } from './sheets/types';

/** What an author reads before connecting Google Drive: what it holds, how a
 *  file moves, and what refuses. */
const GOOGLE_DRIVE_HANDBOOK_CONTENT = `Google Drive with Google Sheets inside it. A connection reads only what it was granted or what it created: grant a folder, file or spreadsheet by its Drive id in a run (\`write drive-[:Grants]-> { Id: "…" }\`). The granted folders and files are the \`Folders\` and \`Files\` collections, and the granted spreadsheets are the \`Spreadsheet\` collection.

### Moving a file

A Drive file's \`File\` holds its bytes. Write it into a folder, or into another system's file field, and listen-fire downloads it from Drive as the bytes arrive. A file from another system, such as a Gmail attachment, is written into a Drive folder the same way.

\`\`\`
function archive_report(run: <manual-[:Invocations]->>) {
  report = only(drive-[f:Files WHERE f.Name == "Q3 report.pdf"]->)
  archive = only(drive-[f:Folders WHERE f.Name == "Archive"]->)
  if (report != null && archive != null) {
    write archive-[:Files]-> { Name: "Q3 report.pdf", File: report.File }
  }
}
\`\`\`

- A Google Doc, Sheet or Slides presentation has no bytes to download, so moving one fails and says which kind it is. Exporting it to another format is not supported yet.
- A file Google will not let the connection download fails with Google's reason.
- If an upload times out or is cut off, the module checks with Google how much of the file arrived and finishes the same upload, so the folder gets one file. If that check fails too, the run fails as a write that may have been applied, and \`listen-fire runs rerun\` will not repeat it.
- Any other write that times out, is cut off or gets an answer the module cannot read fails the same way, naming what it may have made. A write Google refuses did nothing, and a rerun sends it once more. A new spreadsheet that could not be shared with the team fails the run, naming the spreadsheet.
- Text written as \`Content\` is imported as a Google Doc.
- \`Copies\` of a file is only for making a copy: \`write (folder-[:Files]->, file-[:Copies]->) { Name: "…" }\`.

### Reading a cell

A cell is read by its address, which the walk's \`WHERE\` names. Each cell comes back with its \`Cell\` and its \`Value\`.

\`\`\`
function read_rate(run: <manual-[:Invocations]->>) {
  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  if (sheet == null) { fail("no Pipeline Sheet") }
  rate = only(sheet-[c:Cells WHERE c.Cell == "Dashboard!B2"]->)
  if (rate == null) { fail("no rate") }
  return rate.Value
}
\`\`\`

- Several cells are \`c.Cell IN ["Dashboard!B2", "Dashboard!C3"]\`, or an \`OR\` of \`==\`.
- A spreadsheet has no list of its cells, so a walk whose \`WHERE\` names no address fails the run and says which forms it reads.`;

/**
 * Static manifest. No inbound triggers. Two halves over one Google sign in:
 *
 * - Drive's `Folder` and `File` are create only: `createRecord` uploads a
 *   file, imports a Doc, makes a folder, or copies a granted file.
 * - Sheets' `Spreadsheet` and the tables, tabs and cells under it: a create
 *   appends a row (or makes a spreadsheet), and `updateRecord` overwrites a
 *   row resolved through `unique by` (see sheets/row.ts). Rows are never
 *   deleted.
 */
export const GOOGLE_DRIVE_MANIFEST: AdapterManifest = {
  adapterType: GOOGLE_DRIVE_ADAPTER_TYPE,
  displayName: 'Google Drive',
  website: 'https://www.google.com/drive/',
  category: 'Files',
  description:
    'Google Drive and Google Sheets. Save files into Drive folders from your movements, copy a ' +
    'granted file (a template) into a folder, read the Drive tree (folders, files, and file ' +
    'content), and read and append rows of a granted spreadsheet.',
  authoringHints:
    'Drive: the granted folders and files are the `Folders` and `Files` collections; create ' +
    'inside a folder along its edges (`write folder-[:Files]-> { … }`). A connection sees only ' +
    'what it was granted or created: grant a file or folder by its Drive id with ' +
    '`write drive-[:Grants]-> { Id: "…" }` (Google must show it to the Google account and app the connection signed in with; shared drives are not read in this release). Sheets: each Google ' +
    'spreadsheet holds its own tables, tabs and named cells, so ' +
    'this connection publishes ONE `Spreadsheet` collection, not the leaves. ' +
    'Reach a spreadsheet by narrowing it — ' +
    '`-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->` — or describe it ' +
    'by name (`types: ["Pipeline Sheet"]`); its leaves come back as that ' +
    'spreadsheet\'s edges (`Companies (table)`, `Sheet1 (sheet)`, ' +
    '`FX_Rate (cell)`). To name a leaf as a top-level type, start the ' +
    'instance at its spreadsheet — ' +
    '`google_drive(credentials: acme, spreadsheet: "Pipeline Sheet")`; such an instance ' +
    'offers only that spreadsheet. ' +
    'Writing `Spreadsheet` creates a new spreadsheet (`unique by (Title)` ' +
    'reuses an existing one), and cell writes hang off the spreadsheet ' +
    'handle: `write ss-[:Cells]->` / `write ss-[:`Named Cells`]->`. A cell is ' +
    'read by its address in the WHERE: `ss-[c:Cells WHERE c.Cell == "Dashboard!B2"]->`, ' +
    'or `c.Cell IN [...]` for several. One ' +
    'spreadsheet per instance: to reach a second one, narrow to it or ' +
    'construct a second instance.',
  handbookSection: {
    title: 'Google Drive — folders, files and spreadsheets',
    content: GOOGLE_DRIVE_HANDBOOK_CONTENT,
  },
  supportedTriggers: [],
  methods: [
    'listEntryPoints', 'describe', 'edgesFrom', 'resolveEntity', 'createRecord', 'updateRecord',
    'readRecord', 'getFieldValue', 'getRelated', 'resolveFileRef',
  ],
  requiredCredentialType: 'GOOGLE',
  triggerKinds: ['GOOGLE_DRIVE', 'GOOGLE_SHEETS'],
  replaces: ['google_sheets'],
  introspectedSchema: true,
  vocabulary: {
    icon: {
      d: 'M12.01 1.485c-2.082 0-3.754.02-3.743.047.01.02 1.708 3.001 3.774 6.62l3.76 6.574h3.76c2.081 0 3.753-.02 3.742-.047-.005-.02-1.708-3.001-3.775-6.62l-3.76-6.574zm-4.76 1.73a789.828 789.861 0 0 0-3.63 6.319L0 15.868l1.89 3.298 1.885 3.297 3.62-6.335 3.618-6.33-1.88-3.287C8.1 4.704 7.255 3.22 7.25 3.214zm2.259 12.653-.203.348c-.114.198-.96 1.672-1.88 3.287a423.93 423.948 0 0 1-1.698 2.97c-.01.026 3.24.042 7.222.042h7.244l1.796-3.157c.992-1.734 1.85-3.23 1.906-3.323l.104-.167h-7.249z',
      fill: true,
    },
  },
  // Optional entry position: `google_drive(credentials: X, spreadsheet: "Y")`
  // starts the cursor at that granted spreadsheet, so its tabs/tables/cells are
  // the writable roots. Value enum + landed node come from the `Spreadsheet`
  // collection off the meta node.
  positionArgs: [{ name: 'spreadsheet', optionsFrom: SPREADSHEET_META_TYPE, label: 'Spreadsheet' }],
  // Under the `drive.file` scope the Google picker is the only way to grant
  // access to a file a user did not create through the app. Each picker is an
  // action block the hosted platform runs; it keeps what was picked in the
  // install's grants.
  construction: [
    {
      kind: 'action',
      actionKind: 'google-drive-picker',
      label: 'Connect Drive files or folders',
      help: 'Pick files and folders to make them available to your movements.',
    },
    {
      kind: 'action',
      actionKind: 'google-sheets-picker',
      label: 'Connect a Google Sheet',
      help: 'Pick spreadsheets to make their tables available here.',
    },
  ],
};
