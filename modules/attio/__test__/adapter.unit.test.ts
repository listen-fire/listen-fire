// Unit tests for the Attio adapter's file-on-write path (4d_resources.md).
//
// The input-side `_resources` READ path (getRelated scanning a record's
// value envelope for file-shaped entries) has been REMOVED: `_resources` is
// now EXTRACTED-NODE provenance only and is NOT reachable off an input/source
// Attio record position. The one negative test below pins that — a
// `_resources` hop off a stable Attio record drifts (the reference is no
// longer published, so name-resolution rejects it) instead of resolving.
//
// Covers:
//   1. A `_resources` hop off an Attio record position no longer resolves.
//   2. createRecord/updateRecord detect `file`-kind field values (branded
//      `FileRef` descriptors), redeem them for their bytes, and
//      upload them via /v2/files/upload against the record's own id + object
//      slug — keeping them out of the records values envelope. Non-file
//      fields flow through untouched; a record with no file fields triggers
//      no uploads.
//
// API client + linked_object queries are stubbed — no DB, no network; a
// written FileRef's bytes sit in an in-memory document store.

jest.mock('movement-engine/public/log', () => ({
  logger: {
    debug: jest.fn(),
    info: jest.fn(),
    warn: jest.fn(),
    error: jest.fn(),
  },
}));


import type { SourcePosition } from 'movement-engine/public/catalog';
import type { FileRef, WriteInput } from 'movement-engine/public/adapter';

import { ADAPTER_META_TYPE_ID, isStablePosition, makeMetaPosition, makeStablePosition, makeUnstablePosition, positionRecordId } from 'movement-engine/public/catalog';
import {
  AttioAdapter,
  ATTIO_LIST_ENTRY_TYPE_ID,
  ATTIO_LISTS_EDGE,
} from '../adapter';
import { CredentialRefusedError, WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit';

import type { AttioUploadFile } from '../api_client';
import { ATTIO_MANIFEST } from '../manifest';
import { testHost, testFileStore } from './fake_host';
import { fileValue, RESOURCES_REFERENCE_FIELD_ID, type FileValue } from 'movement-engine/public/adapter';
import { instanceSchemaFromDescriptors } from 'movement-engine/public/catalog';
import { logger } from 'movement-engine/public/log';

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

type UploadCall = {
  fileName: string;
  objectSlug: string;
  recordId: string;
  bytes: ArrayBuffer;
  blobType: string;
};

type RecordWriteCall = {
  objectId: string;
  recordId?: string;
  fields: Record<string, unknown>;
};

function makeAdapter(input: {
  teamId: string;
  uploadCalls?: UploadCall[];
  createCalls?: RecordWriteCall[];
  updateCalls?: RecordWriteCall[];
  downloadCalls?: { fileId: string }[];
  webhookCalls?: { subscriptions: unknown }[];
  createdRecordId?: string;
  uploadShouldThrow?: Error;
}): AttioAdapter {
  const adapter = new AttioAdapter(testHost(input.teamId));
  const createdRecordId = input.createdRecordId ?? 'rec-created-1';
  const fakeClient = {
    // The write methods now build the natural-name resolver from the
    // adapter's own introspection (listEntryPoints → warmCatalogs); these
    // tests pass internal recordType ids + attribute-slug field keys, so the
    // resolver just needs to build without throwing (names fall through to
    // identity). One object is enough to satisfy the catalog warm.
    listObjects: async () => [
      { id: 'companies', name: 'Companies', singular: 'Company', slug: 'companies' },
    ],
    listLists: async () => [],
    listAttributes: async () => [],
    downloadFile: async (args: { fileId: string }) => {
      input.downloadCalls?.push({ fileId: args.fileId });
      return {
        body: new Response(DOWNLOAD_BYTES).body,
        size: DOWNLOAD_BYTES.byteLength,
        contentType: 'application/pdf',
      };
    },
    uploadFile: async (args: {
      file: AttioUploadFile;
      fileName: string;
      objectSlug: string;
      recordId: string;
    }) => {
      if (input.uploadShouldThrow) throw input.uploadShouldThrow;
      const source = typeof args.file.source === 'function' ? args.file.source() : args.file.source;
      const chunks: Uint8Array[] = [];
      if (source instanceof Uint8Array) chunks.push(source);
      else if (!(source instanceof ReadableStream)) for await (const chunk of source) chunks.push(chunk);
      const bytes = Buffer.concat(chunks);
      expect(args.file.length).toBe(bytes.byteLength);
      input.uploadCalls?.push({
        fileName: args.fileName,
        objectSlug: args.objectSlug,
        recordId: args.recordId,
        bytes: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
        blobType: args.file.contentType,
      });
      return {
        fileId: 'file-uploaded-1',
        name: args.fileName,
        contentType: args.file.contentType,
        contentSize: bytes.byteLength,
      };
    },
    // The record holds no files beyond those on its attributes.
    listFilesPage: async () => ({ files: [], nextCursor: null }),
    createRecord: async (args: { objectId: string; fields: Record<string, unknown> }) => {
      input.createCalls?.push({ objectId: args.objectId, fields: args.fields });
      return {
        id: { record_id: createdRecordId },
        values: {},
        web_url: 'https://app.attio.com/rec-created-1',
      };
    },
    updateRecord: async (args: {
      objectId: string;
      recordId: string;
      fields: Record<string, unknown>;
    }) => {
      input.updateCalls?.push({
        objectId: args.objectId,
        recordId: args.recordId,
        fields: args.fields,
      });
      return {
        id: { record_id: args.recordId },
        values: {},
        web_url: 'https://app.attio.com/rec-updated-1',
      };
    },
    createWebhook: async (args: { targetUrl: string; subscriptions: unknown }) => {
      input.webhookCalls?.push({ subscriptions: args.subscriptions });
      return { webhookId: 'wh-1', workspaceId: 'ws-1', secret: 'shh', status: 'active' };
    },
    updateWebhook: async (args: { webhookId: string; subscriptions: unknown }) => {
      input.webhookCalls?.push({ subscriptions: args.subscriptions });
      return {};
    },
  } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
  (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
  return adapter;
}

/**
 * A `file`-kind field value as the engine hands it to the target — a branded
 * `FileRef` descriptor of fixed bytes in the document store, so we can assert
 * what reaches `uploadFile`.
 */
const FILE_BYTES = new Uint8Array([1, 2, 3, 4, 5]);
const fileStore = testFileStore();

/** Bytes the fake `downloadFile` streams back — asserted on the read side's
 *  `resolveFileRef`, so we know the FileRef is redeemed through the Attio
 *  download endpoint. */
const DOWNLOAD_BYTES = new Uint8Array([9, 8, 7, 6]);

/** A file the engine writes: the stored descriptor, made a file as the engine
 *  makes one at a typed entry (a dict that spells one is data to the write). */
function makeFileRef(overrides?: { name?: string; contentType?: string }): FileValue {
  return fileValue(
    fileStore.file(Buffer.from(FILE_BYTES), {
      name: overrides?.name ?? 'report.pdf',
      contentType: overrides?.contentType ?? 'application/pdf',
    }),
  );
}

const writeMutationContext = {
  source: { adapterType: 'attio' },
} as unknown as WriteInput['mutationContext'];

// ---------------------------------------------------------------------------
// `_resources` is EXTRACTED-NODE provenance only — the input-side READ path
// (getRelated scanning a record's value envelope for file-shaped entries) has
// been removed. A `_resources` hop off a stable Attio record position no
// longer resolves: it is not a published reference, so it falls through to
// name-resolution and drifts (the loud, correct failure for an unknown edge).
// ---------------------------------------------------------------------------

describe('AttioAdapter `_resources` is not a readable edge', () => {

  it('a `_resources` hop off an Attio record position no longer resolves', async () => {
    const adapter = makeAdapter({ teamId: 'team-no-resources' });
    const position: SourcePosition = makeStablePosition({
      adapterType: 'attio',
      recordType: 'Companies',
      recordId: 'rec-acme',
      data: {
        pitch_deck: [
          {
            file_id: 'file-pitch-123',
            file_url: 'https://attio-cdn.example.com/files/file-pitch-123',
            name: 'pitch.pdf',
            content_type: 'application/pdf',
          },
        ],
      },
    });

    // It's not a published reference of the record type, so name-resolution
    // rejects it as schema drift rather than scanning the value envelope.
    await expect(
      adapter.getRelated({
        position,
        fieldId: RESOURCES_REFERENCE_FIELD_ID,
        direction: 'outgoing',
      }),
    ).rejects.toThrow(/'_resources' is not a known edge/);
  });
});

// ---------------------------------------------------------------------------
// READ side: a record's file-shaped attribute values are reachable as
// `attio:file` positions via `record-[:files]->`, each carrying a `File`
// field that returns a byte-bearing `FileRef`. Symmetric with the
// file-on-write path: the same Attio credential downloads the bytes
// (`GET /v2/files/{file_id}/download`) that the upload path uploads with.
// This is what makes a movement read a file off an Attio source record
// (e.g. extract from / carry forward an attached PDF).
// ---------------------------------------------------------------------------

describe('AttioAdapter file read (`record-[:files]->.`File`)', () => {

  const fileRecordPosition = (): SourcePosition =>
    makeStablePosition({
      adapterType: 'attio',
      // The engine stamps the NATURAL type name on a source-read position;
      // the resolver keys its per-type edge maps by display name.
      recordType: 'Companies',
      recordId: 'rec-acme',
      data: {
        // A file-shaped attribute value (Attio's `[{ file_id, ... }]` shape)
        // plus a plain scalar that must NOT be mistaken for a file.
        pitch_deck: [
          {
            file_id: 'file-pitch-123',
            file_url: 'https://attio-cdn.example.com/files/file-pitch-123',
            name: 'pitch.pdf',
            content_type: 'application/pdf',
          },
        ],
        name: [{ value: 'Acme' }],
      },
    });

  it('publishes a `files` reference on a record descriptor → attio:file', async () => {
    const adapter = makeAdapter({ teamId: 'team-files-describe' });
    const co = await adapter.describe('Companies');
    const filesEdge = co!.references.find((r) => r.fieldId === 'files');
    expect(filesEdge).toBeDefined();
    expect(filesEdge!.targetTypeId).toBe('attio:file');
    expect(filesEdge!.cardinality).toBe('many');
  });

  it('fans a record out into one attio:file position per file value', async () => {
    const adapter = makeAdapter({ teamId: 'team-files-related' });
    const related = await adapter.getRelated({
      position: fileRecordPosition(),
      fieldId: 'Files',
      direction: 'outgoing',
    });
    // Exactly one file — the plain `name` scalar is not file-shaped.
    expect(related).toHaveLength(1);
    // NATURAL recordType — the sentinel spelling (`attio:file`) drifts at
    // resolveFieldId, so every minted position speaks the display name
    // (`File`, system-name-free per adapters/CLAUDE.md rule 5).
    expect(related[0].position.recordType).toBe('File');
  });

  it("the file position's `File` field returns a FileRef this instance redeems for the bytes", async () => {
    const downloadCalls: { fileId: string }[] = [];
    const adapter = makeAdapter({ teamId: 'team-files-fileref', downloadCalls });
    const [related] = await adapter.getRelated({
      position: fileRecordPosition(),
      fieldId: 'Files',
      direction: 'outgoing',
    });

    // Metadata fields resolve off the parsed record (natural display names).
    expect(await adapter.getFieldValue({ position: related.position, fieldId: 'Name' })).toBe('pitch.pdf');
    expect(await adapter.getFieldValue({ position: related.position, fieldId: 'Content Type' })).toBe('application/pdf');
    expect(await adapter.getFieldValue({ position: related.position, fieldId: 'File Id' })).toBe('file-pitch-123');

    // The `File` field is the binary primitive — a branded FileRef.
    const fileRef = (await adapter.getFieldValue({
      position: related.position,
      fieldId: 'File',
    })) as FileRef;
    expect(fileRef).not.toBeNull();
    expect(fileRef.__brand).toBe('FileRef');
    // The descriptor names this instance — its credential — and the stable
    // Attio file id as the handle.
    // The module names its own type and Attio's file id; the host stamps the
    // owning install (its credential) on the way out.
    expect(fileRef.source).toEqual({ adapterType: 'attio', handle: 'file-pitch-123' });
    expect(JSON.parse(JSON.stringify(fileRef))).toEqual(fileRef);

    // The owner streams the bytes via the Attio download endpoint, with the
    // same credential the write path uploads with.
    const resolved = await adapter.download({ ref: fileRef });
    expect(new Uint8Array(await new Response(resolved.source).arrayBuffer())).toEqual(DOWNLOAD_BYTES);
    expect(resolved.size).toBe(DOWNLOAD_BYTES.byteLength);
    expect(resolved.contentType).toBe('application/pdf');
    // The download hit Attio by the file id (the write-side credential).
    expect(downloadCalls).toEqual([{ fileId: 'file-pitch-123' }]);
  });
});

// ---------------------------------------------------------------------------
// Per-list `within` recency key (INV2, trial3-fix 2026-06-01)
//
// A `within` uniqueness clause READS a date field to scope dedup by
// recency. On an Attio LIST ENTRY the natural recency key is `Added to
// list at` — the system timestamp stamped when a record is added to the
// list. That field is NOT returned by `/v2/lists/<id>/attributes` (which
// only carries the list's *custom* attributes), so before the fix it
// never appeared on the per-list synthetic type's descriptor and a
// `within` keyed on it failed `resolveFieldName` at authoring.
//
// The fix surfaces the system entry date as a read-only `kind:'date'`
// field on every per-list descriptor (mirroring W-VAL's object fix:
// system dates are readable recency keys regardless of writability),
// keyed on the `created_at` slug the entries-query filter accepts so the
// dispatch filter is correct.
// ---------------------------------------------------------------------------

function makePerListAdapter(input: { teamId: string }): AttioAdapter {
  const adapter = new AttioAdapter(testHost(input.teamId));
  const fakeClient = {
    listObjects: async () => [
      { id: 'deals', name: 'Deal', singular: 'Deal', slug: 'deals' },
    ],
    listLists: async () => [
      {
        id: 'list-vcdf',
        name: 'VC Deal Flow',
        parentObjectSlugs: ['deals'],
        apiSlug: 'vc_deal_flow',
      },
    ],
    listAttributes: async () => [
      // The list's own custom attributes — the only thing the real
      // `/v2/lists/<id>/attributes` endpoint returns. Note: NO system
      // entry date here, exactly like Attio.
      {
        id: 'attr-stage',
        name: 'Stage',
        type: 'status',
        apiSlug: 'stage',
        isWritable: true,
        isRequired: false,
        isMulti: false,
        options: [{ id: 'o1', name: 'New' }],
      },
    ],
  } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
  (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
  return adapter;
}

const PER_LIST_TYPE_ID = 'VC Deal Flow';

describe('AttioAdapter per-list within recency key (INV2)', () => {
  it('surfaces `Added to list at` as a read-only date field on the per-list descriptor', async () => {
    const adapter = makePerListAdapter({ teamId: 'team-inv2-describe' });
    const descriptor = await adapter.describe(PER_LIST_TYPE_ID);
    expect(descriptor).not.toBeNull();
    const addedAt = descriptor!.fields.find((f) => f.displayName === 'Added to list at');
    expect(addedAt).toBeDefined();
    // It is a date the engine can read for recency — and it is read-only
    // (the system stamps it), which must NOT disqualify it as a `within`
    // key (the W-VAL principle, applied to list entries).
    expect(addedAt!.kind).toBe('date');
    expect(addedAt!.writable).toBe(false);
    // The slug matches the entries-query filter field so a dispatch-time
    // `{ created_at: { $gte: cutoff } }` filter resolves.
    expect(addedAt!.fieldId).toBe('created_at');
    // The list's own custom attributes still come through.
    expect(descriptor!.fields.some((f) => f.displayName === 'Stage')).toBe(true);
  });

  it('does not duplicate the entry date when a custom attribute already claims the slug', async () => {
    const adapter = new AttioAdapter(testHost('team-inv2-collide'));
    const fakeClient = {
      listObjects: async () => [{ id: 'deals', name: 'Deal', singular: 'Deal', slug: 'deals' }],
      listLists: async () => [
        { id: 'list-c', name: 'Collide List', parentObjectSlugs: ['deals'], apiSlug: 'collide_list' },
      ],
      listAttributes: async () => [
        { id: 'attr-c', name: 'Custom Created', type: 'date', apiSlug: 'created_at', isWritable: true, isRequired: false, isMulti: false },
      ],
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
    const descriptor = await adapter.describe('Collide List');
    const createdAtFields = descriptor!.fields.filter((f) => f.fieldId === 'created_at');
    // Exactly one — the custom attribute wins, no synthetic duplicate.
    expect(createdAtFields).toHaveLength(1);
    expect(createdAtFields[0].displayName).toBe('Custom Created');
  });
});

// ---------------------------------------------------------------------------
// Chunk 4 (adapter-capability-contract): describe() carries the filter/order/
// limit capability — per-field (what the source can filter server-side) and
// per-edge (whether/how filter/order/limit push across a relationship).
// ---------------------------------------------------------------------------

function makeCapabilityAdapter(): AttioAdapter {
  const adapter = new AttioAdapter(testHost('team-cap'));
  const fakeClient = {
    listObjects: async () => [
      { id: 'companies', name: 'Company', singular: 'Company', slug: 'companies' },
      { id: 'people', name: 'Person', singular: 'Person', slug: 'people' },
    ],
    listLists: async () => [],
    listAttributes: async () => [
      { id: 'a-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false },
      { id: 'a-seen', name: 'Last Seen', type: 'date', apiSlug: 'last_seen', isWritable: true, isRequired: false, isMulti: false },
      { id: 'a-people', name: 'People', type: 'record-reference', apiSlug: 'associated_people', relationshipObjectId: 'people', isWritable: true, isRequired: false, isMulti: true },
      // A DERIVED reverse-relationship attribute — Attio marks these
      // `is_writable: false` and rejects a PATCH to them.
      { id: 'a-derived', name: 'Team', type: 'record-reference', apiSlug: 'team', relationshipObjectId: 'people', isWritable: false, isRequired: false, isMulti: true },
    ],
  } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
  (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
  return adapter;
}

describe('AttioAdapter.translateFilter pushdown (chunk 7)', () => {
  it('pushes an equality conjunct to a records-query filter', async () => {
    const adapter = makeCapabilityAdapter();
    const result = await adapter.translateFilter({
      expression: {
        type: 'compare',
        op: 'eq',
        left: { type: 'property', propertyTypeId: 'name' },
        right: { type: 'static', value: 'Acme' },
      },
      entityType: 'Company',
    });
    expect((result.native as { kind: string }).kind).toBe('records');
    expect(result.residual).toBeNull();
  });

  it('leaves a non-equality predicate as residual (the engine satisfies it)', async () => {
    const adapter = makeCapabilityAdapter();
    const result = await adapter.translateFilter({
      expression: {
        type: 'compare',
        op: 'gt',
        left: { type: 'property', propertyTypeId: 'last_seen' },
        right: { type: 'static', value: 5 },
      },
      entityType: 'Company',
    });
    expect((result.native as { kind: string }).kind).toBe('all');
    expect(result.residual).not.toBeNull();
  });

  it('splits a mixed WHERE: pushes the equality, keeps the rest as residual', async () => {
    const adapter = makeCapabilityAdapter();
    const result = await adapter.translateFilter({
      expression: {
        type: 'logical',
        op: 'and',
        operands: [
          { type: 'compare', op: 'eq', left: { type: 'property', propertyTypeId: 'name' }, right: { type: 'static', value: 'Acme' } },
          { type: 'compare', op: 'gt', left: { type: 'property', propertyTypeId: 'last_seen' }, right: { type: 'static', value: 5 } },
        ],
      },
      entityType: 'Company',
    });
    expect((result.native as { kind: string }).kind).toBe('records');
    expect(result.residual).not.toBeNull();
  });
});

describe('AttioAdapter capability declarations (chunk 4)', () => {
  it('top-level object collections are natively filterable, and sorted here', async () => {
    const adapter = makeCapabilityAdapter();
    const meta = await adapter.describe('__adapter_meta__');
    expect(meta).not.toBeNull();
    // OBJECT collections carry the native FILTER capability. The order is
    // `bounded` because `getRelated` reads no `orderBy` — the records-query
    // carries the filter and nothing else, so the sort happens in the engine
    // and the declaration says so (D2). The record-owned types (Note / Task /
    // List / Comment / File) have NO root edge at all — they are reached
    // through their parent record (rule 0).
    const objectRefs = meta!.references.filter((ref) => ref.targetTypeId === 'Company');
    expect(objectRefs.length).toBeGreaterThan(0);
    for (const ref of objectRefs) {
      expect(ref.capability).toEqual({ filter: 'native', order: 'bounded', supportsLimit: true });
    }
  });

  it('per-field capability reflects the source-system filter surface', async () => {
    const adapter = makeCapabilityAdapter();
    const co = await adapter.describe('Company');
    expect(co).not.toBeNull();

    const name = co!.fields.find((f) => f.fieldId === 'name');
    expect(name!.capability?.filterOperators).toEqual(['eq', 'neq', 'in', 'contains']);
    expect(name!.capability?.orderable).toBe(true);

    // A date field carries WITHIN (recency) and is orderable.
    const seen = co!.fields.find((f) => f.fieldId === 'last_seen');
    expect(seen!.capability?.filterOperators).toContain('within');
    expect(seen!.capability?.orderable).toBe(true);

    // The synthetic read-only `Created At` is likewise a recency key.
    const created = co!.fields.find((f) => f.displayName === 'Created At');
    expect(created!.capability?.filterOperators).toContain('within');
  });

  it('a record-reference edge is bounded (adapter filters via the shared unit)', async () => {
    const adapter = makeCapabilityAdapter();
    const co = await adapter.describe('Company');
    const peopleEdge = co!.references.find((r) => r.fieldId === 'associated_people');
    expect(peopleEdge!.capability).toEqual({ filter: 'bounded', order: 'bounded', supportsLimit: true });

    // The input-side `_resources` read reference has been removed — it is now
    // EXTRACTED-NODE provenance only and is never published on a record's
    // descriptor. The record's normal references still come through.
    expect(
      co!.references.find((r) => r.fieldId === RESOURCES_REFERENCE_FIELD_ID),
    ).toBeUndefined();
    expect(co!.references.length).toBeGreaterThan(0);
    expect(co!.references.some((r) => r.fieldId === 'associated_people')).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// Layer 13 (one explicit writable): `writable` on an edge is the EXPLICIT write
// promise — absent IS the read-only fact. A record-reference is a real linked
// write (`classifyParentLink` → child-ref fold-in or parent-ref PATCH), so it
// must declare the promise; a derived (non-writable) attribute must not.
// ---------------------------------------------------------------------------
describe('AttioAdapter record-reference write promises (layer 13)', () => {
  it('declares a writable record-reference edge writable, and a derived one read-only', async () => {
    const adapter = makeCapabilityAdapter();
    const co = await adapter.describe('Company');

    // `classifyParentLink` matches the write's edgeName against the
    // record-reference attributes of BOTH endpoints and either folds the value
    // into the create payload (child-ref) or PATCHes the parent
    // (parent-ref → linkParentReference).
    expect(co!.references.find((r) => r.fieldId === 'associated_people')!.writable).toBe(true);

    // Attio rejects a PATCH to a derived reverse-relationship attribute.
    expect(co!.references.find((r) => r.fieldId === 'team')!.writable).toBeUndefined();
  });

  // The blind spot the Affinity sweep found: fixing describe() alone can do
  // nothing if a SECOND projection publishes the edges. Attio's checker
  // currency comes from `instanceSchemaFromDescriptors` over listEntryPoints()
  // + describe() (`instanceSchemaFromOntology` is KG-only), so assert the
  // promise at the checker's currency, not just the descriptor's.
  it('carries the write promise through to the CHECKER projection', async () => {
    const adapter = makeCapabilityAdapter();
    const entries = await adapter.listEntryPoints();
    const descriptors = new Map(
      (
        await Promise.all(
          entries.map(async (e) => [e.typeId, await adapter.describe(e.typeId)] as const),
        )
      ).flatMap(([typeId, d]) => (d ? [[typeId, d] as const] : [])),
    );
    const projection = instanceSchemaFromDescriptors({
      adapterType: 'attio',
      entries,
      descriptors,
      supportsInPlaceUpdate: true,
    });
    const companyEdges = projection.schema.positions.Company!.edges;
    // Named by the attribute's TITLE, not Attio's api slug — these edges are
    // writable, so the slug would otherwise be what an author types.
    expect(companyEdges.associated_people).toBeUndefined();
    expect(companyEdges.People).toMatchObject({ target: 'Person', writable: true });
    expect(companyEdges.Team!.writable).toBeUndefined();
    // The edge-anchored creates keep their promises through the same path.
    expect(companyEdges.Notes).toMatchObject({ target: 'attio:note', writable: true });
    expect(companyEdges.Lists!.writable).toBe(true);
  });

  // The root is a node and its collections are edges: what the meta descriptor
  // declares for one is what the checker gates the hop by (D2). Attio's
  // records-query narrows but takes no sort argument, so the sort runs in the
  // engine — and a per-list root, which pushes NOTHING at all (no filter, no
  // sort), declares `bounded`/`bounded` so a WHERE or ORDER BY there is legal
  // and warned about, rather than silently permissive.
  it('carries the ROOT collection capability through to the CHECKER projection', async () => {
    const adapter = new AttioAdapter(testHost('team-root'));
    const fakeClient = {
      listObjects: async () => [{ id: 'companies', name: 'Company', singular: 'Company', slug: 'companies' }],
      listLists: async () => [
        { id: 'list-1', name: 'VC Deal Flow', parentObjectSlugs: ['companies'] },
      ],
      listAttributes: async () => [
        { id: 'a-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false },
      ],
      listListAttributes: async () => [],
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient =
      async () => fakeClient;

    const entries = await adapter.listEntryPoints();
    const descriptors = new Map(
      (
        await Promise.all(
          entries.map(async (e) => [e.typeId, await adapter.describe(e.typeId)] as const),
        )
      ).flatMap(([typeId, d]) => (d ? [[typeId, d] as const] : [])),
    );
    const metaDescriptor = await adapter.describe(ADAPTER_META_TYPE_ID);
    const { schema, notes } = instanceSchemaFromDescriptors({
      adapterType: 'attio',
      entries,
      descriptors,
      ...(metaDescriptor !== null ? { metaDescriptor } : {}),
      supportsInPlaceUpdate: true,
    });
    expect(schema.collections.Company).toEqual({
      target: 'Company',
      capability: { filter: 'native', order: 'bounded', supportsLimit: true },
    });
    expect(schema.collections['VC Deal Flow']).toEqual({
      target: 'VC Deal Flow',
      capability: { filter: 'bounded', order: 'bounded', supportsLimit: true },
    });
    expect(notes.filter((n) => n.includes('root descriptor'))).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// INV3 (trial3-fix 2026-06-01): WITHIN on `Created At` for an OBJECT.
//
// THE BLIND SPOT this test closes: the W-VAL/INV unit test
// (`translation_agent_within_readable_date.unit.test.ts`) hand-built a
// `Deal` descriptor mock that HARDCODED a `Created At` date field. The
// REAL adapter never produces that field from `listAttributes` — Attio's
// `/v2/objects/<id>/attributes` doesn't reliably return the system
// `created_at` date, and lf-platform's dev-loop fake-channels mock returns zero
// attributes for `deals`. So the agent's real authoring path got
// `resolveFieldName('Created At') → No field named 'Created At'` and
// rolled back, while the unit test stayed green.
//
// Mirroring the INV2 list-entry fix, `buildTypeDescriptor` now injects a
// read-only `Created At` (slug `created_at`) onto every record descriptor.
// These tests exercise the REAL `describe` → `describeRecord` →
// `buildTypeDescriptor` path — the production code the prior mock bypassed.
// ---------------------------------------------------------------------------

function makeRecordAdapter(input: {
  teamId: string;
  attrs: Array<{ id: string; name: string; type: string; apiSlug: string; isWritable: boolean; isRequired: boolean; isMulti: boolean; relationshipObjectId?: string; allowedObjectIds?: string[] }>;
  /** Workspace object catalog. Defaults to the single `Deal` object the
   *  INV3/enum tests describe against; multi-target reference tests need
   *  more than one object in the catalog to have anything to resolve. */
  objects?: Array<{ id: string; name: string; slug: string }>;
}): AttioAdapter {
  const adapter = new AttioAdapter(testHost(input.teamId));
  const fakeClient = {
    listObjects: async () => input.objects ?? [{ id: 'deals', name: 'Deal', singular: 'Deal', slug: 'deals' }],
    // No lists scoped to deals — keeps `describeRecord`'s per-list ref
    // collection empty and focuses the assertion on the object fields.
    listLists: async () => [],
    listAttributes: async () => input.attrs,
  } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
  (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
  return adapter;
}

describe('AttioAdapter object within recency key (INV3)', () => {
  it('surfaces `Created At` as a read-only date on a record descriptor even when listAttributes omits it', async () => {
    // Exactly lf-platform's fake-channels dev-loop shape: object custom attributes
    // with NO system `created_at` (the real Attio attributes endpoint
    // behaves the same). This is what the agent's real path saw.
    const adapter = makeRecordAdapter({
      teamId: 'team-inv3-object',
      attrs: [
        { id: 'attr-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: true, isMulti: false },
        { id: 'attr-stage', name: 'Stage', type: 'status', apiSlug: 'stage', isWritable: true, isRequired: false, isMulti: false },
      ],
    });
    const descriptor = await adapter.describe('Deal');
    expect(descriptor).not.toBeNull();
    const createdAt = descriptor!.fields.find((f) => f.displayName === 'Created At');
    // The crux: it MUST be present so `resolveFieldName('Created At')`
    // resolves on the agent's authoring path — the prior mock faked this.
    expect(createdAt).toBeDefined();
    expect(createdAt!.kind).toBe('date');
    // Read-only — writability must not disqualify a `within` recency key.
    expect(createdAt!.writable).toBe(false);
    // The slug matches the records-query filter field so a dispatch-time
    // `{ created_at: { $gte: cutoff } }` filter resolves.
    expect(createdAt!.fieldId).toBe('created_at');
    // The object's own custom attributes still come through.
    expect(descriptor!.fields.some((f) => f.displayName === 'Name')).toBe(true);
  });

  it('does not duplicate `Created At` when a custom attribute already claims the `created_at` slug', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-inv3-collide',
      attrs: [
        { id: 'attr-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: true, isMulti: false },
        { id: 'attr-c', name: 'Custom Created', type: 'date', apiSlug: 'created_at', isWritable: true, isRequired: false, isMulti: false },
      ],
    });
    const descriptor = await adapter.describe('Deal');
    const createdAtFields = descriptor!.fields.filter((f) => f.fieldId === 'created_at');
    // Exactly one — the object's own attribute wins, no synthetic duplicate.
    expect(createdAtFields).toHaveLength(1);
    expect(createdAtFields[0].displayName).toBe('Custom Created');
  });
});

// ---------------------------------------------------------------------------
// Enum options on descriptors. Attio serves select options and status
// values from dedicated endpoints (`/options`, `/statuses`) — they are
// never inline on the attributes list, so `buildTypeDescriptor` must
// fetch them or every select/status field reaches the extraction
// entity guide as an enum with no allowed values (EXTRACT_VALUE then
// can't see them — ruling 2026-06-10).
// ---------------------------------------------------------------------------

describe('AttioAdapter descriptor enum options', () => {
  function makeEnumAdapter(input: {
    teamId: string;
    statuses?: Record<string, { id: string; name: string }[]>;
    options?: Record<string, { id: string; name: string }[]>;
    failOptions?: boolean;
  }): AttioAdapter {
    const adapter = new AttioAdapter(testHost(input.teamId));
    const fakeClient = {
      listObjects: async () => [{ id: 'deals', name: 'Deal', singular: 'Deal', slug: 'deals' }],
      listLists: async () => [],
      listAttributes: async () => [
        { id: `${input.teamId}-attr-name`, name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: true, isMulti: false },
        { id: `${input.teamId}-attr-stage`, name: 'Stage', type: 'status', apiSlug: 'stage', isWritable: true, isRequired: false, isMulti: false },
        { id: `${input.teamId}-attr-source`, name: 'Source', type: 'select', apiSlug: 'source', isWritable: true, isRequired: false, isMulti: false },
      ],
      listStatuses: async ({ attributeId }: { attributeId: string }) => {
        if (input.failOptions) throw new Error('boom');
        return input.statuses?.[attributeId] ?? [];
      },
      listAttributeOptions: async ({ attributeId }: { attributeId: string }) => {
        if (input.failOptions) throw new Error('boom');
        return input.options?.[attributeId] ?? [];
      },
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient =
      async () => fakeClient;
    return adapter;
  }

  it('populates enumValues for status and select attributes from their dedicated endpoints', async () => {
    const adapter = makeEnumAdapter({
      teamId: 'team-enum-1',
      statuses: {
        'team-enum-1-attr-stage': [
          { id: 's1', name: 'Lead' },
          { id: 's2', name: 'Won' },
        ],
      },
      options: {
        'team-enum-1-attr-source': [
          { id: 'o1', name: 'Inbound' },
          { id: 'o2', name: 'Referral' },
        ],
      },
    });
    const descriptor = await adapter.describe('Deal');
    const stage = descriptor!.fields.find((f) => f.fieldId === 'stage');
    expect(stage?.kind).toBe('enum');
    expect(stage?.enumValues).toEqual(['Lead', 'Won']);
    const source = descriptor!.fields.find((f) => f.fieldId === 'source');
    expect(source?.enumValues).toEqual(['Inbound', 'Referral']);
    // Non-enum fields stay untouched.
    expect(descriptor!.fields.find((f) => f.fieldId === 'name')?.enumValues).toBeUndefined();
  });

  it('degrades to an option-less enum when the options fetch fails (describe must not throw)', async () => {
    const adapter = makeEnumAdapter({ teamId: 'team-enum-2', failOptions: true });
    const descriptor = await adapter.describe('Deal');
    const stage = descriptor!.fields.find((f) => f.fieldId === 'stage');
    expect(stage?.kind).toBe('enum');
    expect(stage?.enumValues).toBeUndefined();
  });
});

// ---------------------------------------------------------------------------
// Reference-valued uniqueness (compound identity). The engine folds a
// resolved parent neighbour into the resolve record as `{ id }` under the
// reference's fieldId (evaluate.ts resolveEdgeContext). The adapter must
// translate that into Attio's reference filter (`target_record_id`) so
// "deals unique by associated company" actually narrows the candidate
// search — previously the whole branch was skipped.
// ---------------------------------------------------------------------------

describe('AttioAdapter reference-valued uniqueness resolution', () => {
  function makeResolveAdapter(input: {
    teamId: string;
    onFilter: (filter: unknown) => void;
  }): AttioAdapter {
    const adapter = new AttioAdapter(testHost(input.teamId));
    const fakeClient = {
      listObjects: async () => [{ id: 'obj-deals', name: 'Deals', singular: 'Deal', slug: 'deals' }],
      listLists: async () => [],
      listAttributes: async () => [
        { id: 'attr-dname', name: 'Name', type: 'text', apiSlug: 'name', isMulti: false },
        {
          id: 'attr-company',
          name: 'Associated Company',
          type: 'record-reference',
          apiSlug: 'associated_company',
          isMulti: false,
          relationshipObjectId: 'obj-companies',
        },
      ],
      queryRecordsWithFilter: async ({ filter }: { filter: unknown }) => {
        input.onFilter(filter);
        return [{ id: { record_id: 'rec-deal-1' }, values: {} }];
      },
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient =
      async () => fakeClient;
    return adapter;
  }

  it('translates a folded `{ id }` neighbour into a target_record_id filter', async () => {
    let capturedFilter: unknown;
    const adapter = makeResolveAdapter({
      teamId: 'team-ref-resolve',
      onFilter: (f) => {
        capturedFilter = f;
      },
    });
    const result = await adapter.resolveEntity({
      recordType: 'Deals',
      candidates: [],
      constraints: {
        any: [{ all: [{ field: 'name' }, { field: 'associated_company' }] }],
      },
      record: {
        name: 'Series A',
        associated_company: { id: 'rec-acme-co' },
      },
    } as never);

    expect(capturedFilter).toEqual({
      name: { $eq: 'Series A' },
      associated_company: { target_record_id: { $eq: 'rec-acme-co' } },
    });
    expect(result.candidates).toEqual([
      { adapterType: 'attio', externalId: 'rec-deal-1', data: {} },
    ]);
  });

  it('still skips `{ id }` values on non-reference attributes', async () => {
    let queried = false;
    const adapter = makeResolveAdapter({
      teamId: 'team-ref-skip',
      onFilter: () => {
        queried = true;
      },
    });
    const result = await adapter.resolveEntity({
      recordType: 'Deals',
      candidates: [],
      constraints: { any: [{ all: [{ field: 'name' }] }] },
      record: { name: { id: 'not-a-reference-shape' } },
    } as never);
    expect(queried).toBe(false);
    expect(result.candidates).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// A record's Changes: each object's records hang their changes off `Changes`,
// landing on the object's own change type, and a webhook delivery is the
// arrivals on them (changes.ts).
// ---------------------------------------------------------------------------

describe('AttioAdapter — a record’s Changes', () => {
  const STAGE_AT = '2026-11-01T09:00:00.000Z';
  function makeChangesAdapter(teamId: string, records: Record<string, unknown> = {}): AttioAdapter {
    const adapter = new AttioAdapter(testHost(teamId));
    const attr = (slug: string, name: string, type: string) => ({ id: `${slug}-attr`, name, type, isMulti: false, isRequired: false, isUnique: false, isWritable: true, apiSlug: slug });
    const fakeClient = {
      listObjects: async () => [
        { id: 'deals-uuid', name: 'Deals', singular: 'Deal', slug: 'deals' },
        { id: 'companies-uuid', name: 'Companies', singular: 'Company', slug: 'companies' },
      ],
      listLists: async () => [],
      listAttributes: async (args: { objectId?: string }) =>
        args.objectId === 'deals-uuid' ? [attr('name', 'Name', 'text'), attr('stage', 'Stage', 'status')] : [attr('name', 'Name', 'text')],
      listStatuses: async () => [],
      listAttributeOptions: async () => [],
      getRecord: async ({ recordId }: { objectId: string; recordId: string }) => {
        const record = records[recordId];
        if (record === undefined) throw Object.assign(new Error('Not found'), { status: 404 });
        return record;
      },
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
    return adapter;
  }
  const deal = {
    id: { workspace_id: 'w', object_id: 'deals-uuid', record_id: 'deal-1' },
    created_at: '2026-10-30T08:00:00.000Z',
    values: { name: [{ value: 'Osprey', active_from: '2026-10-30T08:00:00.000Z' }], stage: [{ status: { title: 'Diligence' }, active_from: STAGE_AT }] },
  };
  const delivery = (...events: Array<{ event_type: string; object_id: string; record_id: string; attribute_id?: string }>) => ({
    webhook_id: 'wh-1',
    events: events.map(({ event_type, ...id }) => ({ event_type, id: { workspace_id: 'w', ...id }, actor: { type: 'workspace-member', id: 'm-1' } })),
  });

  it('every object’s records list Changes, each landing on the object’s own change type, carrying the record', async () => {
    const adapter = makeChangesAdapter('team-changes-edge');
    const deals = await adapter.describe('Deals');
    expect(deals!.references.find((r) => r.name === 'Changes')).toMatchObject({
      targetTypeId: 'DealChange',
      readable: false,
      listenable: true,
      delivery: 'connection',
      identity: 'Id',
      attributes: true,
      carries: ['Deals'],
    });
    const companies = await adapter.describe('Companies');
    expect(companies!.references.find((r) => r.name === 'Changes')?.targetTypeId).toBe('CompanyChange');
  });

  it('a change type’s Field is an enum of its object’s attributes, and it walks to its record', async () => {
    const adapter = makeChangesAdapter('team-changes-type');
    const change = await adapter.describe('DealChange');
    const fields = Object.fromEntries(change!.fields.map((f) => [f.displayName, f]));
    expect(fields['Kind']).toMatchObject({ kind: 'enum', enumValues: ['created', 'updated', 'deleted'] });
    expect(fields['Field']).toMatchObject({ kind: 'enum', enumValues: ['Name', 'Stage'] });
    expect(change!.references).toEqual([expect.objectContaining({ fieldId: 'Deal', name: 'Deal', targetTypeId: 'Deals', cardinality: 'one' })]);
  });

  it('an update arrives on its record’s Changes, naming the attribute, carrying the record, at the value’s time', async () => {
    const adapter = makeChangesAdapter('team-changes-update', { 'deal-1': deal });
    const { events, arrivals } = await adapter.preprocessInbound({ raw: delivery({ event_type: 'record.updated', object_id: 'deals-uuid', record_id: 'deal-1', attribute_id: 'stage-attr' }) });
    expect(events).toEqual([]);
    expect(arrivals).toHaveLength(1);
    const [arrival] = arrivals;
    expect(arrival).toMatchObject({
      edge: 'Changes',
      key: 'deal-1',
      landing: { recordType: 'DealChange', fields: { Kind: 'updated', Field: 'Stage', Record: 'deal-1' } },
      parents: [{ recordId: 'deal-1', recordType: 'Deals', fields: { Name: 'Osprey', Stage: 'Diligence', 'Created At': deal.created_at } }],
      about: { recordType: 'Deals', externalId: 'deal-1' },
      occurredAt: STAGE_AT,
    });
    expect(arrival!.landing.recordId).toBe(arrival!.identity);
    expect(arrival!.landing.fields['Id']).toBe(arrival!.identity);
  });

  it('the sender\'s claim is on the event, branded: the workspace member who made a change is its Changed By', async () => {
    const adapter = makeChangesAdapter('team-changes-actor', { 'deal-1': deal });
    const changed = (await adapter.describe('DealChange'))?.fields.find((f) => f.displayName === 'Changed By');
    expect(changed).toMatchObject({ kind: 'string', brands: ['claim:attio/user_id'], mayBeAbsent: true, required: false, writable: false });
    const { arrivals } = await adapter.preprocessInbound({ raw: delivery({ event_type: 'record.updated', object_id: 'deals-uuid', record_id: 'deal-1', attribute_id: 'stage-attr' }) });
    const [arrival] = arrivals;
    if (arrival === undefined) throw new Error('no change arrived');
    expect(arrival.landing.fields['Changed By']).toBe('m-1');
    expect(arrival).not.toHaveProperty('actor');
  });

  it('a change by no member says nobody: a webhook naming no actor, an api token, or the system gives no Changed By', async () => {
    const adapter = makeChangesAdapter('team-changes-no-actor', { 'deal-1': deal });
    const named = (actor: unknown) => ({
      webhook_id: 'wh-1',
      events: [{ event_type: 'record.updated', id: { workspace_id: 'w', object_id: 'deals-uuid', record_id: 'deal-1', attribute_id: 'stage-attr' }, ...(actor !== undefined ? { actor } : {}) }],
    });
    const changedBy = async (actor: unknown) => {
      const [arrival] = (await adapter.preprocessInbound({ raw: named(actor) })).arrivals;
      if (arrival === undefined) throw new Error('no change arrived');
      return arrival.landing.fields['Changed By'];
    };
    expect(await changedBy(undefined)).toBeNull();
    expect(await changedBy({ type: 'workspace-member', id: null })).toBeNull();
    expect(await changedBy({ type: 'api-token', id: 'm-1' })).toBeNull();
    expect(await changedBy({ type: 'system', id: null })).toBeNull();
    expect(await changedBy({ type: 'workspace-member', id: 'm-9' })).toBe('m-9');
  });

  it('declares no actor identity methods', () => {
    expect(ATTIO_MANIFEST.methods).not.toContain('getActorCandidates');
    expect(ATTIO_MANIFEST.methods).not.toContain('extractActor');
  });

  it('a redelivered change names the same identity; the attribute’s next value is another change', async () => {
    const records: Record<string, unknown> = { 'deal-1': deal };
    const adapter = makeChangesAdapter('team-changes-identity', records);
    const stage = delivery({ event_type: 'record.updated', object_id: 'deals-uuid', record_id: 'deal-1', attribute_id: 'stage-attr' });
    const first = (await adapter.preprocessInbound({ raw: stage })).arrivals[0]!.identity;
    expect((await adapter.preprocessInbound({ raw: stage })).arrivals[0]!.identity).toBe(first);
    records['deal-1'] = { ...deal, values: { ...deal.values, stage: [{ status: { title: 'Passed' }, active_from: '2026-11-01T10:00:00.000Z' }] } };
    expect((await adapter.preprocessInbound({ raw: stage })).arrivals[0]!.identity).not.toBe(first);
  });

  it('a batch is its arrivals in order, each record read once; a deleted record carries none', async () => {
    let reads = 0;
    const records = new Proxy({ 'deal-1': deal } as Record<string, unknown>, { get: (target, key: string) => (reads++, target[key]) });
    const adapter = makeChangesAdapter('team-changes-batch', records);
    const { arrivals } = await adapter.preprocessInbound({
      raw: delivery(
        { event_type: 'record.created', object_id: 'deals-uuid', record_id: 'deal-1' },
        { event_type: 'record.updated', object_id: 'deals-uuid', record_id: 'deal-1', attribute_id: 'name-attr' },
        { event_type: 'record.deleted', object_id: 'companies-uuid', record_id: 'co-9' },
        { event_type: 'note.created', object_id: 'deals-uuid', record_id: 'deal-1' },
      ),
    });
    expect(reads).toBe(1);
    expect(arrivals.map((a) => [a.landing.recordType, a.landing.fields['Kind'], a.landing.fields['Field']])).toEqual([
      ['DealChange', 'created', undefined],
      ['DealChange', 'updated', 'Name'],
      ['CompanyChange', 'deleted', undefined],
    ]);
    expect(arrivals[0]).toMatchObject({ occurredAt: deal.created_at });
    expect(arrivals[2]).toMatchObject({ key: 'co-9', parents: [null] });
    expect(arrivals[2]).not.toHaveProperty('occurredAt');
  });

  it('a run waits on a record’s Changes under its record id; another edge is refused', async () => {
    const adapter = makeChangesAdapter('team-changes-await');
    await expect(adapter.arrivals.awaitKeys({ edge: 'Changes', heads: [{ recordId: 'deal-1' }] })).resolves.toEqual([{ key: 'deal-1' }]);
    await expect(adapter.arrivals.awaitKeys({ edge: 'Notes', heads: [{ recordId: 'deal-1' }] })).rejects.toThrow(/'Notes' is not a listenable edge/);
  });

  it('a change reads its fields flat and walks to its record as Attio holds it now', async () => {
    const adapter = makeChangesAdapter('team-changes-walk', { 'deal-1': deal });
    const change = makeStablePosition({ adapterType: 'attio', recordType: 'DealChange', recordId: 'x', data: { Id: 'x', Kind: 'updated', Field: 'Stage', Record: 'deal-1' } });
    await expect(adapter.getFieldValue({ position: change, fieldId: 'Field' } as never)).resolves.toBe('Stage');
    const [related] = await adapter.getRelated({ position: change, fieldId: 'Deal', direction: 'outgoing' } as never);
    expect(related?.position).toMatchObject({ recordType: 'Deals' });
    expect(positionRecordId(related!.position)).toBe('deal-1');
  });
});

describe('AttioAdapter.getRelated — list entry → parent record', () => {
  function makeEntryAdapter(teamId: string): AttioAdapter {
    const adapter = new AttioAdapter(testHost(teamId));
    const fakeClient = {
      listObjects: async () => [
        { id: 'uuid-companies', name: 'Companies', singular: 'Company', slug: 'companies' },
        { id: 'uuid-people', name: 'People', singular: 'Person', slug: 'people' },
      ],
      listLists: async () => [],
      getRecord: async ({ recordId }: { objectId: string; recordId: string }) => ({
        id: { record_id: recordId },
        values: { name: [{ value: 'Acme' }] },
        web_url: null,
      }),
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient =
      async () => fakeClient;
    return adapter;
  }

  const entryPosition = (parentObject: string | null): SourcePosition =>
    makeStablePosition({
      adapterType: 'attio',
      recordType: ATTIO_LIST_ENTRY_TYPE_ID,
      recordId: 'entry-1',
      data: { parent_record_id: 'co-1', parent_object: parentObject, Stage: 'Diligence' },
    });

  it('hydrates the parent record when the object edge matches parent_object', async () => {
    const adapter = makeEntryAdapter('team-entry-rec-1');
    const related = await adapter.getRelated({
      position: entryPosition('companies'),
      fieldId: 'Companies',
      direction: 'outgoing',
    });
    expect(related).toHaveLength(1);
    const [hit] = related;
    expect(isStablePosition(hit.position)).toBe(true);
    expect(hit.position.recordType).toBe('Companies');
    expect(positionRecordId(hit.position)).toBe('co-1');
  });

  it('yields nothing when the object edge does not match the entry parent object', async () => {
    const adapter = makeEntryAdapter('team-entry-rec-2');
    const related = await adapter.getRelated({
      position: entryPosition('companies'),
      fieldId: 'People',
      direction: 'outgoing',
    });
    expect(related).toEqual([]);
  });

  it('yields nothing when the entry parent object cannot be confirmed', async () => {
    const adapter = makeEntryAdapter('team-entry-rec-3');
    const related = await adapter.getRelated({
      position: entryPosition(null),
      fieldId: 'Companies',
      direction: 'outgoing',
    });
    expect(related).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// File-on-write (4d_resources.md): createRecord/updateRecord turn a
// `file`-kind field's `FileRef` value into an Attio /v2/files/upload, instead
// of passing the raw FileRef into the records values envelope (which the API
// rejects). The adapter redeems the FileRef for its bytes and uploads them against the record's own id + object slug.
// ---------------------------------------------------------------------------

describe('AttioAdapter file-on-write', () => {
  it('createRecord: uploads a file-kind field against the new record, keeps it out of the values envelope', async () => {
    const uploadCalls: UploadCall[] = [];
    const createCalls: RecordWriteCall[] = [];
    const adapter = makeAdapter({
      teamId: 'team-fow-1',
      uploadCalls,
      createCalls,
      createdRecordId: 'rec-new-co',
    });

    const result = await adapter.createRecord({
      recordType: 'Companies',
      fields: {
        name: 'Acme',
        pitch_deck: makeFileRef({ name: 'deck.pdf', contentType: 'application/pdf' }),
      },
      mutationContext: writeMutationContext,
    });

    // The record was created from the NON-file fields only — the FileRef
    // never reaches the values envelope.
    expect(createCalls).toHaveLength(1);
    expect(createCalls[0].objectId).toBe('companies');
    expect(createCalls[0].fields).toEqual({ name: 'Acme' });
    expect(createCalls[0].fields).not.toHaveProperty('pitch_deck');

    // The file uploaded against the freshly-created record id + object slug.
    expect(uploadCalls).toHaveLength(1);
    expect(uploadCalls[0].objectSlug).toBe('companies');
    expect(uploadCalls[0].recordId).toBe('rec-new-co');
    expect(uploadCalls[0].fileName).toBe('deck.pdf');
    expect(new Uint8Array(uploadCalls[0].bytes)).toEqual(FILE_BYTES);

    expect(result.externalId).toBe('rec-new-co');
  });

  it('createRecord: a record with no file fields performs no uploads or fetches', async () => {
    const uploadCalls: UploadCall[] = [];
    const createCalls: RecordWriteCall[] = [];
    const adapter = makeAdapter({ teamId: 'team-fow-2', uploadCalls, createCalls });

    await adapter.createRecord({
      recordType: 'Companies',
      fields: { name: 'Beta', domain: 'beta.com' },
      mutationContext: writeMutationContext,
    });

    // Non-file fields pass through verbatim; nothing is stripped.
    expect(createCalls[0].fields).toEqual({ name: 'Beta', domain: 'beta.com' });
    expect(uploadCalls).toHaveLength(0);
  });

  it('createRecord: multi-cardinality file field uploads each FileRef in the array', async () => {
    const uploadCalls: UploadCall[] = [];
    const createCalls: RecordWriteCall[] = [];
    const adapter = makeAdapter({
      teamId: 'team-fow-3',
      uploadCalls,
      createCalls,
      createdRecordId: 'rec-multi',
    });

    await adapter.createRecord({
      recordType: 'Companies',
      fields: {
        name: 'Gamma',
        attachments: [
          makeFileRef({ name: 'a.pdf' }),
          makeFileRef({ name: 'b.pdf' }),
        ],
      },
      mutationContext: writeMutationContext,
    });

    expect(createCalls[0].fields).toEqual({ name: 'Gamma' });
    expect(uploadCalls).toHaveLength(2);
    expect(uploadCalls.map((c) => c.fileName).sort()).toEqual(['a.pdf', 'b.pdf']);
    expect(uploadCalls.every((c) => c.recordId === 'rec-multi')).toBe(true);
  });

  it('updateRecord: uploads a file-kind field against the existing record id', async () => {
    const uploadCalls: UploadCall[] = [];
    const updateCalls: RecordWriteCall[] = [];
    const adapter = makeAdapter({ teamId: 'team-fow-4', uploadCalls, updateCalls });

    await adapter.updateRecord({
      recordType: 'Companies',
      externalId: 'rec-existing',
      fields: {
        stage: 'Won',
        contract: makeFileRef({ name: 'signed.pdf' }),
      },
      mutationContext: writeMutationContext,
    });

    // Scalar fields patched without the FileRef.
    expect(updateCalls).toHaveLength(1);
    expect(updateCalls[0].recordId).toBe('rec-existing');
    expect(updateCalls[0].fields).toEqual({ stage: 'Won' });

    // File uploaded against the existing record id.
    expect(uploadCalls).toHaveLength(1);
    expect(uploadCalls[0].recordId).toBe('rec-existing');
    expect(uploadCalls[0].objectSlug).toBe('companies');
    expect(uploadCalls[0].fileName).toBe('signed.pdf');
  });

  it('updateRecord: no file fields → no uploads, scalar patch only', async () => {
    const uploadCalls: UploadCall[] = [];
    const updateCalls: RecordWriteCall[] = [];
    const adapter = makeAdapter({ teamId: 'team-fow-5', uploadCalls, updateCalls });

    await adapter.updateRecord({
      recordType: 'Companies',
      externalId: 'rec-x',
      fields: { stage: 'Lost' },
      mutationContext: writeMutationContext,
    });

    expect(updateCalls[0].fields).toEqual({ stage: 'Lost' });
    expect(uploadCalls).toHaveLength(0);
  });

  it('createRecord: a FileRef with no way back to its bytes is a write error', async () => {
    const adapter = makeAdapter({ teamId: 'team-fow-6' });
    await expect(
      adapter.createRecord({
        recordType: 'Companies',
        fields: { logo: fileValue({ __brand: 'FileRef', name: 'x.png', size: 4 }) },
        mutationContext: writeMutationContext,
      }),
      // The host's refusal surfaces as the write error (the platform's own
      // wording is the file redemption's, pinned by its tests).
    ).rejects.toThrow(/no such file: x\.png/);
  });

  it('createRecord: a file with no length is refused before anything is sent, as a write that was not applied', async () => {
    const uploadCalls: UploadCall[] = [];
    const createCalls: RecordWriteCall[] = [];
    const adapter = makeAdapter({ teamId: 'team-fow-8', uploadCalls, createCalls });
    const error = await adapter
      .createRecord({ recordType: 'Companies', fields: { logo: fileValue({ __brand: 'FileRef', name: 'x.png' }) }, mutationContext: writeMutationContext })
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toHaveProperty('message', expect.stringContaining('AttioAdapter.createRecord: file value "x.png" carries no length'));
    expect(error).toHaveProperty('message', expect.stringContaining('A file made from a web address'));
    expect(error).toHaveProperty('message', expect.stringContaining('came from a module or was stored'));
    expect(createCalls).toHaveLength(0);
    expect(uploadCalls).toHaveLength(0);
  });

  it('createRecord: a file over 50 MB is refused before the record is written, as not applied', async () => {
    const uploadCalls: UploadCall[] = [];
    const createCalls: RecordWriteCall[] = [];
    const adapter = makeAdapter({ teamId: 'team-fow-10', uploadCalls, createCalls });
    const error = await adapter
      .createRecord({ recordType: 'Companies', fields: { logo: fileValue({ __brand: 'FileRef', name: 'huge.pdf', size: 50 * 1024 * 1024 + 1 }) }, mutationContext: writeMutationContext })
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toHaveProperty('message', expect.stringContaining('50 MB'));
    expect(createCalls).toHaveLength(0);
    expect(uploadCalls).toHaveLength(0);
  });

  it('updateRecord: a file with no length is refused before the record is patched, naming updateRecord', async () => {
    const uploadCalls: UploadCall[] = [];
    const updateCalls: RecordWriteCall[] = [];
    const adapter = makeAdapter({ teamId: 'team-fow-9', uploadCalls, updateCalls });
    const error = await adapter
      .updateRecord({ recordType: 'Companies', externalId: 'rec-existing', fields: { stage: 'Won', logo: fileValue({ __brand: 'FileRef', name: 'x.png' }) }, mutationContext: writeMutationContext })
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toHaveProperty('message', expect.stringContaining('AttioAdapter.updateRecord: file value "x.png" carries no length'));
    expect(error).toHaveProperty('message', expect.stringContaining('A file made from a web address'));
    expect(updateCalls).toHaveLength(0);
    expect(uploadCalls).toHaveLength(0);
  });

  it('createRecord: a failed byte retrieval surfaces as a write error', async () => {
    const adapter = makeAdapter({ teamId: 'team-fow-7' });
    const failing = fileValue({
      __brand: 'FileRef',
      name: 'deck.pdf',
      size: 4,
      source: { store: 'document', objectUri: 'mem://doc/gone' },
    });
    await expect(
      adapter.createRecord({
        recordType: 'Companies',
        fields: { deck: failing },
        mutationContext: writeMutationContext,
      }),
    // The host could not produce the bytes: a write error, not a silent drop.
    ).rejects.toThrow(/no such file: deck\.pdf/);
  });
});

// ---------------------------------------------------------------------------
// parentLink — record→record relationship writes (a child action authored
// under a parent via an edge). The reference attribute can live on either
// object, so the adapter must wire the correct side.
// ---------------------------------------------------------------------------

type LinkCall = { objectId: string; recordId?: string; fields: Record<string, unknown> };

function makeLinkAdapter(input: {
  teamId: string;
  attrsByObject: Record<string, unknown[]>;
  createCalls: LinkCall[];
  updateCalls: LinkCall[];
  parentRecordValues?: Record<string, unknown>;
  /** What the PATCH of the parent throws, if it fails. */
  updateFails?: Error;
  /** The first PATCH (counted from 0) that throws `updateFails`; every one when absent. */
  updateFailsFrom?: number;
}): AttioAdapter {
  const adapter = new AttioAdapter(testHost(input.teamId));
  const fakeClient = {
    listObjects: async () => [
      { id: 'obj-people', slug: 'people', name: 'People', singular: 'Person' },
      { id: 'obj-comp', slug: 'companies', name: 'Companies', singular: 'Company' },
    ],
    listLists: async () => [],
    listAttributes: async ({ objectId }: { objectId?: string }) =>
      input.attrsByObject[objectId ?? ''] ?? [],
    getRecord: async ({ recordId }: { objectId: string; recordId: string }) => ({
      id: { record_id: recordId },
      values: input.parentRecordValues ?? {},
      web_url: null,
    }),
    createRecord: async (args: { objectId: string; fields: Record<string, unknown> }) => {
      input.createCalls.push({ objectId: args.objectId, fields: args.fields });
      return { id: { record_id: 'person-new' }, values: {}, web_url: null };
    },
    updateRecord: async (args: { objectId: string; recordId: string; fields: Record<string, unknown> }) => {
      input.updateCalls.push({ objectId: args.objectId, recordId: args.recordId, fields: args.fields });
      if (input.updateFails !== undefined && input.updateCalls.length > (input.updateFailsFrom ?? 0)) throw input.updateFails;
      return { id: { record_id: args.recordId }, values: {}, web_url: null };
    },
  } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
  (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () =>
    fakeClient;
  return adapter;
}

const refAttr = (apiSlug: string, relationshipObjectId: string, isMulti: boolean) => ({
  id: `attr-${apiSlug}`,
  name: apiSlug,
  type: 'record-reference' as const,
  isMulti,
  relationshipObjectId,
  apiSlug,
  isWritable: true,
});

describe('AttioAdapter.createRecord — parentLink relationship', () => {

  it('child-ref: sets the reference on the child create when the edge lives on the child', async () => {
    const createCalls: LinkCall[] = [];
    const updateCalls: LinkCall[] = [];
    const adapter = makeLinkAdapter({
      teamId: 'team-link-a',
      attrsByObject: {
        'obj-people': [refAttr('company', 'obj-comp', false)],
        'obj-comp': [],
      },
      createCalls,
      updateCalls,
    });
    await adapter.createRecord({
      recordType: 'People',
      fields: { name: 'Jonas Lindqvist' },
      mutationContext: writeMutationContext,
      parentLinks: [{ recordType: 'Companies', externalId: 'comp-1', edgeName: 'company' }],
    });
    expect(createCalls).toHaveLength(1);
    expect(createCalls[0].fields.company).toEqual([
      { target_object: 'companies', target_record_id: 'comp-1' },
    ]);
    // No follow-up parent update — the link rode the child create.
    expect(updateCalls).toHaveLength(0);
  });

  it('parent-ref: unions the child into the parent multi-reference when the edge lives on the parent', async () => {
    const createCalls: LinkCall[] = [];
    const updateCalls: LinkCall[] = [];
    const adapter = makeLinkAdapter({
      teamId: 'team-link-b',
      attrsByObject: {
        'obj-people': [],
        'obj-comp': [refAttr('team', 'obj-people', true)],
      },
      createCalls,
      updateCalls,
      // Company already has one team member — the new person must be unioned in.
      parentRecordValues: { team: [{ target_object: 'people', target_record_id: 'person-existing' }] },
    });
    await adapter.createRecord({
      recordType: 'People',
      fields: { name: 'Jonas Lindqvist' },
      mutationContext: writeMutationContext,
      parentLinks: [{ recordType: 'Companies', externalId: 'comp-1', edgeName: 'team' }],
    });
    expect(createCalls).toHaveLength(1);
    expect(createCalls[0].fields.team).toBeUndefined(); // not set on the child
    expect(updateCalls).toHaveLength(1);
    expect(updateCalls[0]).toMatchObject({ objectId: 'obj-comp', recordId: 'comp-1' });
    expect(updateCalls[0].fields.team).toEqual([
      { target_object: 'people', target_record_id: 'person-existing' },
      { target_object: 'people', target_record_id: 'person-new' },
    ]);
  });

  it('an author names the edge by its TITLE; the write lands on the api slug', async () => {
    const createCalls: LinkCall[] = [];
    const updateCalls: LinkCall[] = [];
    const adapter = makeLinkAdapter({
      teamId: 'team-link-titled',
      attrsByObject: {
        // Title ("Company") and api slug ("parent_object") diverge — the
        // program text carries the title, the payload carries the slug.
        'obj-people': [{ ...refAttr('parent_object', 'obj-comp', false), name: 'Company' }],
        'obj-comp': [],
      },
      createCalls,
      updateCalls,
    });
    await adapter.createRecord({
      recordType: 'People',
      fields: { name: 'Jonas Lindqvist' },
      mutationContext: writeMutationContext,
      parentLinks: [{ recordType: 'Companies', externalId: 'comp-1', edgeName: 'Company' }],
    });
    expect(createCalls[0].fields.parent_object).toEqual([
      { target_object: 'companies', target_record_id: 'comp-1' },
    ]);
  });

  // The record exists once the create answered, so a failure linking it may
  // not say "not applied": running the write again would create a second one.
  it.each([
    ['a spent 429', new WriteNotAppliedError('PATCH /v2/objects/companies/records/comp-1: HTTP 429 after 4 attempts; the write was not applied')],
    ['a refused credential', new CredentialRefusedError('Attio refused the token')],
  ])('parent-ref: %s on the link after the create says the write may have been applied', async (_name, failure) => {
    const adapter = makeLinkAdapter({
      teamId: `team-link-fails-${_name}`,
      attrsByObject: { 'obj-people': [], 'obj-comp': [refAttr('team', 'obj-people', true)] },
      createCalls: [],
      updateCalls: [],
      updateFails: failure,
    });
    const written = adapter.createRecord({
      recordType: 'People',
      fields: { name: 'Jonas Lindqvist' },
      mutationContext: writeMutationContext,
      parentLinks: [{ recordType: 'Companies', externalId: 'comp-1', edgeName: 'team' }],
    });
    await expect(written).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(written).rejects.toMatchObject({ cause: failure, message: expect.stringContaining('person-new') });
  });

  // An update with no field of its own to change first reads the record, so
  // its first write is a parent's link: once one link was applied, a later
  // failure may not say "not applied", since running it again repeats that link.
  const linkOnlyUpdate = (adapter: AttioAdapter) =>
    adapter.updateRecord({
      recordType: 'People',
      externalId: 'person-1',
      fields: {},
      mutationContext: writeMutationContext,
      parentLinks: [
        { recordType: 'Companies', externalId: 'comp-1', edgeName: 'team' },
        { recordType: 'Companies', externalId: 'comp-2', edgeName: 'team' },
      ],
    });

  it('an update that only links: the second link refused after the first was applied says the write may have been applied', async () => {
    const refused = new CredentialRefusedError('Attio refused the token');
    const updateCalls: LinkCall[] = [];
    const adapter = makeLinkAdapter({
      teamId: 'team-link-second-refused',
      attrsByObject: { 'obj-people': [], 'obj-comp': [refAttr('team', 'obj-people', true)] },
      createCalls: [],
      updateCalls,
      updateFails: refused,
      updateFailsFrom: 1,
    });
    const written = linkOnlyUpdate(adapter);
    await expect(written).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(written).rejects.toMatchObject({ cause: refused, message: expect.stringContaining('person-1') });
    expect(updateCalls.map((call) => call.recordId)).toEqual(['comp-1', 'comp-2']);
  });

  it('an update that only links: the first link refused stays not applied', async () => {
    const refused = new CredentialRefusedError('Attio refused the token');
    const updateCalls: LinkCall[] = [];
    const adapter = makeLinkAdapter({
      teamId: 'team-link-first-refused',
      attrsByObject: { 'obj-people': [], 'obj-comp': [refAttr('team', 'obj-people', true)] },
      createCalls: [],
      updateCalls,
      updateFails: refused,
    });
    await expect(linkOnlyUpdate(adapter)).rejects.toBe(refused);
    expect(updateCalls.map((call) => call.recordId)).toEqual(['comp-1']);
  });
});

// ---------------------------------------------------------------------------
// actor-reference ("User") fields — e.g. Deal owner, Created by. These are
// SETTABLE by email, not edges. Regression: they were mapped to kind
// 'reference', never added to `references`, and silently dropped by
// schema_projection — so a required User field disappeared from the editor.
// ---------------------------------------------------------------------------

function makeActorAdapter(input: {
  teamId: string;
  createCalls?: RecordWriteCall[];
}): AttioAdapter {
  const adapter = new AttioAdapter(testHost(input.teamId));
  const fakeClient = {
    listObjects: async () => [{ id: 'deals', name: 'Deal', singular: 'Deal', slug: 'deals' }],
    listLists: async () => [],
    listAttributes: async () => [
      {
        id: 'attr-owner',
        name: 'Deal owner',
        type: 'actor-reference',
        apiSlug: 'deal_owner',
        isWritable: true,
        isRequired: true,
        isMulti: false,
      },
      {
        id: 'attr-name',
        name: 'Deal name',
        type: 'text',
        apiSlug: 'deal_name',
        isWritable: true,
        isRequired: true,
        isMulti: false,
      },
    ],
    listWorkspaceMembers: async () => [
      { id: 'wm-jonas', firstName: 'Jonas', lastName: 'L', email: 'jonas@example.com' },
    ],
    createRecord: async (args: { objectId: string; fields: Record<string, unknown> }) => {
      input.createCalls?.push({ objectId: args.objectId, fields: args.fields });
      return {
        id: { record_id: 'deal-created-1' },
        values: {},
        web_url: 'https://app.attio.com/deal-created-1',
      };
    },
  } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
  (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
  return adapter;
}

describe('AttioAdapter actor-reference (User) fields', () => {
  it('describe surfaces an actor-reference attribute as a writable, required field (not an edge)', async () => {
    const adapter = makeActorAdapter({ teamId: 'team-actor-describe' });
    const descriptor = await adapter.describe('Deal');
    expect(descriptor).not.toBeNull();

    const owner = descriptor!.fields.find((f) => f.displayName === 'Deal owner');
    expect(owner).toBeDefined();
    expect(owner!.kind).toBe('string');
    expect(owner!.writable).toBe(true);
    expect(owner!.required).toBe(true);

    // It must NOT have leaked into references (that's record-reference's lane);
    // an actor-reference is a settable value, not a traversable edge.
    expect(descriptor!.references.some((r) => r.fieldId === 'deal_owner')).toBe(false);
  });

  it('createRecord resolves an owner email to the workspace-member write shape (case-insensitive)', async () => {
    const createCalls: RecordWriteCall[] = [];
    const adapter = makeActorAdapter({ teamId: 'team-actor-write', createCalls });

    await adapter.createRecord({
      recordType: 'Deal',
      fields: { deal_owner: 'Jonas@Example.com', deal_name: 'Acme deal' },
      mutationContext: writeMutationContext,
    });

    expect(createCalls).toHaveLength(1);
    expect(createCalls[0].fields.deal_owner).toEqual([
      { referenced_actor_type: 'workspace-member', referenced_actor_id: 'wm-jonas' },
    ]);
    // Non-actor fields pass through untouched.
    expect(createCalls[0].fields.deal_name).toBe('Acme deal');
  });

  it('createRecord drops an owner email that matches no workspace member', async () => {
    const createCalls: RecordWriteCall[] = [];
    const adapter = makeActorAdapter({ teamId: 'team-actor-unresolved', createCalls });

    await adapter.createRecord({
      recordType: 'Deal',
      fields: { deal_owner: 'external-founder@startup.com', deal_name: 'Acme deal' },
      mutationContext: writeMutationContext,
    });

    expect(createCalls).toHaveLength(1);
    expect(createCalls[0].fields).not.toHaveProperty('deal_owner');
    expect(createCalls[0].fields.deal_name).toBe('Acme deal');
  });
});

// One webhook serves every listen on a connection's `Changes`. Attio rejects
// a webhook subscription that omits `filter` (400 validation_type on
// `subscriptions[].filter`): every subscription carries it, `null` meaning
// every record of the event.
describe('ensureEventSubscription — one webhook for the arrivals on Changes', () => {
  it('creates a webhook taking every record event, with filter: null on each', async () => {
    const webhookCalls: { subscriptions: unknown }[] = [];
    const adapter = makeAdapter({ teamId: 'team-webhook-create', webhookCalls });

    const result = await adapter.ensureEventSubscription({ edge: 'Changes', callbackUrl: 'https://example.test/cb' });

    expect(result).toEqual({ externalId: 'wh-1', secret: 'shh' });
    expect(webhookCalls).toHaveLength(1);
    expect(webhookCalls[0].subscriptions).toEqual([
      { event_type: 'record.created', filter: null },
      { event_type: 'record.updated', filter: null },
      { event_type: 'record.deleted', filter: null },
    ]);
  });

  it('keeps the webhook it holds for the URL', async () => {
    const webhookCalls: { subscriptions: unknown }[] = [];
    const adapter = makeAdapter({ teamId: 'team-webhook-held', webhookCalls });
    await expect(adapter.ensureEventSubscription({ edge: 'Changes', callbackUrl: 'https://example.test/cb', current: { externalId: 'wh-existing' } })).resolves.toBeUndefined();
    expect(webhookCalls).toEqual([]);
  });

  it('refuses an edge that is not listenable', async () => {
    const adapter = makeAdapter({ teamId: 'team-webhook-edge' });
    await expect(adapter.ensureEventSubscription({ edge: 'Notes', callbackUrl: 'https://example.test/cb' })).rejects.toThrow(/'Notes' is not a listenable edge/);
  });
});

describe('the generic List Entry', () => {
  it('the generic `List Entry` publishes NO parent up-hop — the empty intersection (layer 11)', async () => {
    const adapter = makeRootReadAdapter('team-generic-listentry');
    const descriptor = await adapter.describe('List Entry');
    // No Companies/People/... parent up-hops on the generic union; the parent
    // is reached by narrowing to a list (the webhook event's per-list edge).
    expect(descriptor!.references.find((r) => r.fieldId === 'Companies')).toBeUndefined();
    expect(descriptor!.references.find((r) => r.fieldId === 'People')).toBeUndefined();
    // Only the genuinely-universal attachable reads survive (every entry can
    // carry notes/tasks/comments).
    expect(descriptor!.references.every((r) => ['Notes', 'Tasks', 'Comments'].includes(r.fieldId))).toBe(true);
  });
});

// Hardening guard (sibling of the attio:companies drift): a record-reference
// whose target object can't be named from the workspace catalog must be DROPPED,
// not emitted with the raw object UUID as its targetTypeId — an unresolvable
// target leaks an internal id and drifts at traversal-time field resolution.
describe('describe — record-reference to an un-nameable object is dropped', () => {
  it('keeps a resolvable reference (natural target) and drops one whose object is absent', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-rel-drop',
      attrs: [
        { id: 'a-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false },
        // target 'deals' IS in the catalog → resolves to the natural 'Deal'
        { id: 'a-ok', name: 'Related', type: 'record-reference', apiSlug: 'related_deal', isWritable: true, isRequired: false, isMulti: false, relationshipObjectId: 'deals' },
        // target UUID is NOT in the catalog → the edge is dropped (no UUID leak)
        { id: 'a-ghost', name: 'Ghost', type: 'record-reference', apiSlug: 'ghost', isWritable: true, isRequired: false, isMulti: false, relationshipObjectId: 'ghost-object-uuid' },
      ],
    });
    const d = await adapter.describe('Deal');
    expect(d!.references.find((r) => r.fieldId === 'related_deal')?.targetTypeId).toBe('Deal');
    expect(d!.references.find((r) => r.fieldId === 'ghost')).toBeUndefined();
    expect(d!.references.every((r) => r.targetTypeId !== 'ghost-object-uuid')).toBe(true);
  });
});

// A record-reference created through the Attio UI arrives with
// `relationship: null` — Attio only mints the paired `relationship` for its own
// built-in links. Its targets live in `config.record_reference.allowed_object_ids`
// instead. Reading targets from `relationship` alone made EVERY UI-created
// reference invisible: no edge, and (worse) it fell through to the field branch
// where kind `reference` is silently discarded by the movement projection — a
// phantom that is neither field nor edge, with nothing logged.
describe('describe — record-reference with relationship: null (UI-created)', () => {
  const ATTIO_OBJECTS = [
    { id: 'deals', name: 'Deal', singular: 'Deal', slug: 'deals' },
    { id: 'people', name: 'Person', singular: 'Person', slug: 'people' },
    { id: 'companies', name: 'Company', singular: 'Company', slug: 'companies' },
  ];
  const NAME_ATTR = { id: 'a-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false };

  beforeEach(() => {
    (logger.warn as jest.Mock).mockClear();
  });

  it('declares the edge from allowed_object_ids when relationship is absent', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-allowed-single',
      objects: ATTIO_OBJECTS,
      attrs: [
        NAME_ATTR,
        { id: 'a-gps', name: 'GPs', type: 'record-reference', apiSlug: 'gps', isWritable: true, isRequired: false, isMulti: true, allowedObjectIds: ['people'] },
      ],
    });
    const d = await adapter.describe('Deal');
    const gps = d!.references.find((r) => r.fieldId === 'gps');
    expect(gps).toBeDefined();
    // The fieldId MUST stay the api slug — `getRecordReferenceTargets` keys the
    // runtime traversal on it, so any other identity breaks the read.
    expect(gps!.targetTypeId).toBe('Person');
    expect(gps!.name).toBe('GPs');
    expect(gps!.cardinality).toBe('many');
    expect(gps!.writable).toBe(true);
    // …and it must NOT also land as a (silently-discarded) reference field.
    expect(d!.fields.find((f) => f.fieldId === 'gps')).toBeUndefined();
  });

  it('a single-valued allowed reference is cardinality one', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-allowed-one',
      objects: ATTIO_OBJECTS,
      attrs: [
        NAME_ATTR,
        { id: 'a-lead', name: 'Lead Partner', type: 'record-reference', apiSlug: 'lead_partner', isWritable: false, isRequired: true, isMulti: false, allowedObjectIds: ['people'] },
      ],
    });
    const d = await adapter.describe('Deal');
    const lead = d!.references.find((r) => r.fieldId === 'lead_partner')!;
    expect(lead.cardinality).toBe('one');
    expect(lead.required).toBe(true);
    // Attio marks derived / read-only attributes unwritable — no write promise.
    expect(lead.writable).toBeUndefined();
  });

  it('publishes a multi-target reference as ONE edge over the whole target set', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-allowed-multi',
      objects: ATTIO_OBJECTS,
      attrs: [
        NAME_ATTR,
        { id: 'a-any', name: 'Counterparty', type: 'record-reference', apiSlug: 'counterparty', isWritable: true, isRequired: false, isMulti: false, allowedObjectIds: ['people', 'companies'] },
      ],
    });
    const d = await adapter.describe('Deal');
    const ref = d!.references.find((r) => r.fieldId === 'counterparty')!;
    expect(ref.targetTypeIds).toEqual(['Person', 'Company']);
    // The single field stays honest — it is one of the members, so a consumer
    // that reads only it names a type the edge really can land on.
    expect(ref.targetTypeIds).toContain(ref.targetTypeId);
    expect(d!.fields.find((f) => f.fieldId === 'counterparty')).toBeUndefined();
  });

  it('drops an uncatalogued member LOUDLY and publishes the rest as the union', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-allowed-multi-partial',
      objects: ATTIO_OBJECTS,
      attrs: [
        NAME_ATTR,
        { id: 'a-any', name: 'Counterparty', type: 'record-reference', apiSlug: 'counterparty', isWritable: true, isRequired: false, isMulti: false, allowedObjectIds: ['people', 'companies', 'ghost-object-uuid'] },
      ],
    });
    const d = await adapter.describe('Deal');
    const ref = d!.references.find((r) => r.fieldId === 'counterparty')!;
    expect(ref.targetTypeIds).toEqual(['Person', 'Company']);
    expect(
      (logger.warn as jest.Mock).mock.calls.some(([msg]) =>
        String(msg).includes('ghost-object-uuid'),
      ),
    ).toBe(true);
  });

  it('a set that resolves to ONE member is an ordinary single-target edge', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-allowed-multi-one',
      objects: ATTIO_OBJECTS,
      attrs: [
        NAME_ATTR,
        { id: 'a-any', name: 'Counterparty', type: 'record-reference', apiSlug: 'counterparty', isWritable: true, isRequired: false, isMulti: false, allowedObjectIds: ['people', 'ghost-object-uuid'] },
      ],
    });
    const d = await adapter.describe('Deal');
    const ref = d!.references.find((r) => r.fieldId === 'counterparty')!;
    expect(ref.targetTypeId).toBe('Person');
    expect(ref.targetTypeIds).toBeUndefined();
  });

  it('skips an UNRESTRICTED reference (no allowed_object_ids) LOUDLY', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-allowed-none',
      objects: ATTIO_OBJECTS,
      attrs: [
        NAME_ATTR,
        { id: 'a-any', name: 'Anything', type: 'record-reference', apiSlug: 'anything', isWritable: true, isRequired: false, isMulti: false },
        { id: 'a-empty', name: 'Empty', type: 'record-reference', apiSlug: 'empty', isWritable: true, isRequired: false, isMulti: false, allowedObjectIds: [] },
      ],
    });
    const d = await adapter.describe('Deal');
    for (const slug of ['anything', 'empty']) {
      expect(d!.references.find((r) => r.fieldId === slug)).toBeUndefined();
      expect(d!.fields.find((f) => f.fieldId === slug)).toBeUndefined();
      expect((logger.warn as jest.Mock).mock.calls.some(([msg]) => String(msg).includes(slug))).toBe(true);
    }
  });

  it('an allowed target absent from the workspace catalog is skipped LOUDLY, never emitted as a raw UUID', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-allowed-ghost',
      objects: ATTIO_OBJECTS,
      attrs: [
        NAME_ATTR,
        { id: 'a-ghost', name: 'Ghost', type: 'record-reference', apiSlug: 'ghost', isWritable: true, isRequired: false, isMulti: false, allowedObjectIds: ['ghost-object-uuid'] },
      ],
    });
    const d = await adapter.describe('Deal');
    expect(d!.references.find((r) => r.fieldId === 'ghost')).toBeUndefined();
    expect(d!.references.every((r) => r.targetTypeId !== 'ghost-object-uuid')).toBe(true);
    expect(d!.fields.find((f) => f.fieldId === 'ghost')).toBeUndefined();
    expect((logger.warn as jest.Mock).mock.calls.some(([msg]) => String(msg).includes('ghost'))).toBe(true);
  });

  it('relationship wins when BOTH are present (built-in links keep their paired target)', async () => {
    const adapter = makeRecordAdapter({
      teamId: 'team-allowed-both',
      objects: ATTIO_OBJECTS,
      attrs: [
        NAME_ATTR,
        { id: 'a-both', name: 'Company', type: 'record-reference', apiSlug: 'associated_company', isWritable: true, isRequired: false, isMulti: false, relationshipObjectId: 'companies', allowedObjectIds: ['companies'] },
      ],
    });
    const d = await adapter.describe('Deal');
    expect(d!.references.find((r) => r.fieldId === 'associated_company')!.targetTypeId).toBe('Company');
  });
});

import { flattenAttioRecordValues } from '../adapter';
import { extractAttioValue } from '../attributes';

// Attio status / select values nest the chosen option under `status` /
// `option` with a human `title`. Reading them back must yield that title —
// the raw envelope stringifies as "[object Object]" AND makes the engine's
// re-check of a pushed-down `Deal stage == "Lead"` filter compare an object
// to a string, silently matching nothing (found live on the demo team,
// 2026-07-07).
describe('extractAttioValue — status and select options', () => {
  it('reads a status value back as its option title', () => {
    expect(
      extractAttioValue([
        { active_from: '2026-07-07', status: { id: { status_id: 's1' }, title: 'Lead', is_archived: false } },
      ]),
    ).toBe('Lead');
  });

  it('reads a select value back as its option title', () => {
    expect(
      extractAttioValue([
        { active_from: '2026-07-07', option: { id: { option_id: 'o1' }, title: 'SAAS', is_archived: false } },
      ]),
    ).toBe('SAAS');
  });

  it('plain scalar values are unchanged', () => {
    expect(extractAttioValue([{ value: 42 }])).toBe(42);
  });
});

describe('flattenAttioRecordValues — status and select options', () => {
  it('flattens status and select to their option titles', () => {
    expect(
      flattenAttioRecordValues({
        stage: [{ status: { title: 'Won 🎉' } }],
        categories: [{ option: { title: 'Technology' } }],
        name: [{ value: 'Acme' }],
      }),
    ).toEqual({ stage: 'Won 🎉', categories: 'Technology', name: 'Acme' });
  });
});

// ---------------------------------------------------------------------------
// readable means readable (7_readable_means_readable.md) — the entry list's
// promises, the root reads behind them, and the record-reference traversal.
// Verified against Attio's OpenAPI spec: GET /v2/notes and GET /v2/tasks take
// no required filters (root-enumerable → category 3, reads wired below);
// comments have no list endpoint and GET /v2/files requires object+record_id
// (child types → category 1, readable: false).
// ---------------------------------------------------------------------------

/** An adapter whose fake client covers the introspection + root-read surface. */
function makeRootReadAdapter(teamId: string): AttioAdapter {
  const adapter = new AttioAdapter(testHost(teamId));
  const attr = (input: {
    slug: string;
    name: string;
    type: string;
    relationshipObjectId?: string;
  }) => ({
    id: `${input.slug}-id`,
    name: input.name,
    description: null,
    type: input.type,
    isMulti: false,
    relationshipObjectId: input.relationshipObjectId,
    isRequired: false,
    isUnique: false,
    isWritable: true,
    apiSlug: input.slug,
  });
  const fakeClient = {
    listObjects: async () => [
      { id: 'companies-uuid', name: 'Companies', singular: 'Company', slug: 'companies' },
      { id: 'people-uuid', name: 'People', singular: 'Person', slug: 'people' },
    ],
    listLists: async () => [
      { id: 'hot-uuid', name: 'Hot Leads', parentObjectSlugs: ['companies'], apiSlug: 'hot_leads' },
    ],
    listAttributes: async (args: { objectId?: string; listId?: string }) => {
      if (args.listId === 'hot-uuid') return [attr({ slug: 'stage', name: 'Stage', type: 'status' })];
      if (args.objectId === 'people-uuid') {
        return [
          attr({ slug: 'name', name: 'Name', type: 'personal-name' }),
          attr({
            slug: 'parent_object',
            name: 'Company',
            type: 'record-reference',
            relationshipObjectId: 'companies-uuid',
          }),
        ];
      }
      return [attr({ slug: 'name', name: 'Name', type: 'text' })];
    },
    listStatuses: async () => [],
    listAttributeOptions: async () => [],
    listWorkspaceMembers: async () => [
      { id: 'member-1', firstName: 'Ada', lastName: 'Lovelace', email: 'ada@example.com' },
    ],
    // The record-scope params (parent_object/parent_record_id, linked_object/
    // linked_record_id) mirror the real endpoints' OPTIONAL filters: absent ⇒
    // the workspace enumeration (the root read), present ⇒ one record's rows
    // (the record-scoped edge read). The fake honours them so a test can pin
    // that the adapter actually SENDS the scope.
    listNotesPage: async ({
      offset,
      parentObject,
      parentRecordId,
    }: {
      limit: number;
      offset: number;
      parentObject?: string;
      parentRecordId?: string;
    }) => {
      const all = [
        {
          id: { workspace_id: 't', note_id: 'note-1' },
          title: 'First note',
          content_plaintext: 'hello',
          parent_object: 'companies',
          parent_record_id: 'rec-1',
          created_at: '2026-07-01T00:00:00Z',
        },
        {
          id: { workspace_id: 't', note_id: 'note-2' },
          title: 'Someone else’s note',
          content_plaintext: 'other',
          parent_object: 'companies',
          parent_record_id: 'rec-OTHER',
          created_at: '2026-07-01T01:00:00Z',
        },
      ];
      if (offset > 0) return [];
      return all
        .filter((n) => (parentObject ? n.parent_object === parentObject : true))
        .filter((n) => (parentRecordId ? n.parent_record_id === parentRecordId : true));
    },
    listTasksPage: async ({
      offset,
      linkedObject,
      linkedRecordId,
    }: {
      limit: number;
      offset: number;
      linkedObject?: string;
      linkedRecordId?: string;
    }) => {
      const all = [
        {
          id: { workspace_id: 't', task_id: 'task-1' },
          content_plaintext: 'call Acme',
          deadline_at: null,
          is_completed: false,
          completed_at: null,
          created_at: '2026-07-02T00:00:00Z',
          linked: { object: 'companies', recordId: 'rec-1' },
        },
        {
          id: { workspace_id: 't', task_id: 'task-2' },
          content_plaintext: 'call Someone Else',
          deadline_at: null,
          is_completed: false,
          completed_at: null,
          created_at: '2026-07-02T01:00:00Z',
          linked: { object: 'companies', recordId: 'rec-OTHER' },
        },
      ];
      if (offset > 0) return [];
      return all
        .filter((t) => (linkedObject ? t.linked.object === linkedObject : true))
        .filter((t) => (linkedRecordId ? t.linked.recordId === linkedRecordId : true))
        .map(({ linked: _linked, ...t }) => t);
    },
    listThreadsPage: async (input: {
      limit: number;
      offset: number;
      recordId?: string;
      object?: string;
      entryId?: string;
      list?: string;
    }) => {
      if (input.offset > 0) return [];
      // One thread on rec-1 (companies); one on entry-1 (hot-uuid list).
      const recordThread = {
        id: { workspace_id: 't', thread_id: 'thread-1' },
        created_at: '2026-07-04T00:00:00Z',
        comments: [
          {
            id: { workspace_id: 't', comment_id: 'comment-1' },
            thread_id: 'thread-1',
            content_plaintext: 'Let’s close this',
            resolved_at: null,
            created_at: '2026-07-04T00:00:00Z',
            author: { type: 'workspace-member', id: 'member-1' },
          },
        ],
      };
      const entryThread = {
        id: { workspace_id: 't', thread_id: 'thread-2' },
        created_at: '2026-07-05T00:00:00Z',
        comments: [
          {
            id: { workspace_id: 't', comment_id: 'comment-2' },
            thread_id: 'thread-2',
            content_plaintext: 'Entry-side remark',
            resolved_at: null,
            created_at: '2026-07-05T00:00:00Z',
            author: { type: 'api-token', id: null },
          },
        ],
      };
      if (input.recordId === 'rec-1' && input.object === 'companies') return [recordThread];
      if (input.entryId === 'entry-1' && input.list === 'hot-uuid') return [entryThread];
      return [];
    },
    listFilesPage: async ({ object, recordId }: { object: string; recordId: string; cursor?: string }) =>
      object === 'companies' && recordId === 'rec-1'
        ? {
            files: [
              {
                file_type: 'file' as const,
                id: { workspace_id: 't', file_id: 'file-api-1' },
                name: 'attached.pdf',
                content_type: 'application/pdf',
                created_at: '2026-07-06T00:00:00Z',
              },
            ],
            nextCursor: null,
          }
        : { files: [], nextCursor: null },
    queryListEntriesPage: async ({ offset }: { listId: string; limit: number; offset: number }) =>
      offset === 0
        ? [
            {
              entryId: 'entry-1',
              parentRecordId: 'rec-1',
              parentObjectId: 'companies',
              entryValues: { stage: [{ status: { title: 'New' } }] },
              createdAt: '2026-07-03T00:00:00Z',
            },
          ]
        : [],
    getRecord: async ({ recordId }: { objectId: string; recordId: string }) => ({
      id: { record_id: recordId },
      values: { name: [{ value: 'Acme' }] },
    }),
  };
  (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient =
    async () => fakeClient;
  return adapter;
}

const attioMeta = makeMetaPosition('attio') as SourcePosition;

describe('AttioAdapter listEntryPoints — readable means readable', () => {
  it('publishes honest root promises per entry (rule 0: access lives where access is real)', async () => {
    const adapter = makeRootReadAdapter('team-entry-honesty');
    const entries = await adapter.listEntryPoints();
    const byName = new Map(entries.map((e) => [e.displayName, e]));
    // Records OWN their tasks and notes — no root promise at all. Both are
    // reached AND created through the record (`record-[:Tasks]->` /
    // `record-[:Notes]->`); the workspace-wide GET is API-shape rule 0 reverses.
    expect(byName.get('Task')).toMatchObject({ readable: false, writable: false });
    expect(byName.get('Note')).toMatchObject({ readable: false, writable: false });
    // Per-list roots stay READABLE — a list's entries are list-native
    // (enumerated by the list, POST /v2/lists/{list}/entries/query, not by a
    // record), a real root read (rule 8). But NOT writable: a per-list ENTRY
    // needs the parent record `createPerListEntry` attaches to, which a root
    // write can't supply — so the entry WRITE moved to `<record>-[:Lists]->`
    // and the top-level list write now fails at the checker, not at run time.
    expect(byName.get('Hot Leads')).toMatchObject({ readable: true, writable: false });
    // Reachable ONLY through their parent: no root promise at all. Lists
    // live under their parent object (`record-[:Lists]->`); comments and
    // files live on the record (reads AND creates).
    expect(byName.get('List')).toMatchObject({ readable: false, writable: false });
    expect(byName.get('Comment')).toMatchObject({ readable: false, writable: false });
    expect(byName.get('File')).toMatchObject({ readable: false, writable: false });
    expect(byName.get('List Entry')).toMatchObject({ readable: false, writable: false });
    // A record's change type is named, never listed: it is reached on the
    // record's own `Changes`.
    expect(byName.get('CompanyChange')).toMatchObject({ readable: false, writable: false });
    expect(byName.get('Webhook Event')).toBeUndefined();
  });

  it('the inert scope declaration is gone from every entry', async () => {
    const adapter = makeRootReadAdapter('team-entry-scope');
    const entries = await adapter.listEntryPoints();
    expect(entries.every((e) => e.scope === undefined)).toBe(true);
  });

  it('the entry list and the meta node publish the same root edges', async () => {
    const adapter = makeRootReadAdapter('team-entry-walk-agree');
    const entries = await adapter.listEntryPoints();
    const meta = await adapter.describe('__adapter_meta__');
    const metaEdgeNames = new Set(meta!.references.map((r) => r.name ?? r.fieldId));
    for (const entry of entries) {
      if (entry.readable || entry.writable) {
        expect(metaEdgeNames.has(entry.collectionName ?? entry.displayName)).toBe(true);
        // ...and make the same write promise on it.
        const edge = meta!.references.find((r) => (r.name ?? r.fieldId) === (entry.collectionName ?? entry.displayName));
        expect({ edge: edge?.fieldId, writable: edge?.writable === true }).toEqual({
          edge: edge?.fieldId,
          writable: entry.writable === true,
        });
      }
    }
    // ...no meta edge exists for ANY record-owned type (rule 0): Note and Task
    // are record-owned exactly like List / Comment / File, so none carries a
    // root edge — reached only through the record.
    const byField = new Map(meta!.references.map((r) => [r.fieldId, r]));
    expect(byField.has('List')).toBe(false);
    expect(byField.has('Comment')).toBe(false);
    expect(byField.has('File')).toBe(false);
    expect(byField.has('Note')).toBe(false);
    expect(byField.has('Task')).toBe(false);
  });
});

describe('AttioAdapter root collection reads (the wired category-3 reads)', () => {
  it('a root Note read fails loudly, pointing at the record path', async () => {
    const adapter = makeRootReadAdapter('team-root-notes');
    await expect(
      adapter.getRelated({ position: attioMeta, fieldId: 'Note', direction: 'outgoing' }),
    ).rejects.toThrow(/notes live on the record they annotate/);
  });

  it('a root Task read fails loudly, pointing at the record path', async () => {
    const adapter = makeRootReadAdapter('team-root-tasks');
    await expect(
      adapter.getRelated({ position: attioMeta, fieldId: 'Task', direction: 'outgoing' }),
    ).rejects.toThrow(/tasks live on the record they belong to/);
  });

  it('record-[:Lists]-> lands on the lists under the record’s object (rule 0)', async () => {
    const adapter = makeRootReadAdapter('team-record-lists');
    const company = makeStablePosition({
      adapterType: 'attio',
      recordType: 'Companies',
      recordId: 'rec-1',
      data: {},
    });
    const results = await adapter.getRelated({
      position: company,
      fieldId: 'Lists',
      direction: 'outgoing',
    });
    expect(results).toHaveLength(1);
    // Lands on THIS object's membership type (layer 12), agreeing with the
    // `Lists` edge target — not the generic `List`.
    expect(results[0].position.recordType).toBe('Companies List');
    await expect(
      adapter.getFieldValue({ position: results[0].position, fieldId: 'Name' }),
    ).resolves.toBe('Hot Leads');
    // An object no list scopes to has none.
    const person = makeStablePosition({
      adapterType: 'attio',
      recordType: 'People',
      recordId: 'person-1',
      data: {},
    });
    await expect(
      adapter.getRelated({ position: person, fieldId: 'Lists', direction: 'outgoing' }),
    ).resolves.toEqual([]);
  });

  it('a root List read fails loudly, pointing at the parent-object path', async () => {
    const adapter = makeRootReadAdapter('team-root-lists');
    await expect(
      adapter.getRelated({ position: attioMeta, fieldId: 'List', direction: 'outgoing' }),
    ).rejects.toThrow(/lists live under their parent object/);
  });

  it('a per-list root read yields the list entries as per-list positions', async () => {
    const adapter = makeRootReadAdapter('team-root-perlist');
    const results = await adapter.getRelated({
      position: attioMeta,
      fieldId: 'Hot Leads',
      direction: 'outgoing',
    });
    expect(results).toHaveLength(1);
    const position = results[0].position;
    expect(position.recordType).toBe('Hot Leads');
    expect(positionRecordId(position)).toBe('entry-1');
    await expect(adapter.getFieldValue({ position, fieldId: 'Stage' })).resolves.toBe('New');
  });

  it('the streaming and eager meta reads agree', async () => {
    const adapter = makeRootReadAdapter('team-root-agree');
    // A per-list root collection streams (the record-owned Note/Task roots now
    // throw); the eager and streaming meta hops must yield the same entries.
    const eager = await adapter.getRelated({
      position: attioMeta,
      fieldId: 'Hot Leads',
      direction: 'outgoing',
    });
    const streamed: string[] = [];
    for await (const r of adapter.iterateRelated({
      position: attioMeta,
      fieldId: 'Hot Leads',
      direction: 'outgoing',
    })) {
      streamed.push(positionRecordId(r.position) ?? '');
    }
    expect(streamed).toEqual(eager.map((r) => positionRecordId(r.position) ?? ''));
    expect(eager.length).toBeGreaterThan(0);
  });

  it('iterateRelatedPage pages a root collection with Attio\'s offset as the cursor', async () => {
    const adapter = makeRootReadAdapter('team-root-paged');
    const PAGE = 500;
    const TOTAL = PAGE + 3;
    const offsets: number[] = [];
    const inner = (adapter as unknown as { getApiClient: () => Promise<Record<string, unknown>> }).getApiClient;
    (adapter as unknown as { getApiClient: () => Promise<Record<string, unknown>> }).getApiClient = async () => ({
      ...(await inner()),
      queryRecordsPage: async ({ offset, limit }: { objectId: string; limit: number; offset: number }) => {
        offsets.push(offset);
        return Array.from({ length: Math.max(0, Math.min(limit, TOTAL - offset)) }, (_, i) => ({
          id: { record_id: `rec-${offset + i}` },
          values: {},
        }));
      },
    });
    const input = { position: attioMeta, fieldId: 'Companies', direction: 'outgoing' as const };

    const first = await adapter.iterateRelatedPage(input);
    expect(first.items).toHaveLength(PAGE);
    expect(first.nextCursor).toBe(PAGE);
    const second = await adapter.iterateRelatedPage(input, first.nextCursor);
    expect(second.items.map((r) => positionRecordId(r.position))).toEqual(['rec-500', 'rec-501', 'rec-502']);
    expect(second.nextCursor).toBeUndefined();
    expect(offsets).toEqual([0, PAGE]);

    // The stream is the same pages walked to the end.
    const streamed: string[] = [];
    for await (const r of adapter.iterateRelated(input)) streamed.push(positionRecordId(r.position) ?? '');
    expect(streamed).toHaveLength(TOTAL);
    expect(streamed[TOTAL - 1]).toBe('rec-502');
  });

  it('a list-scoped collection hydrates parents lazily: iterateRelated stopped after one item fetches one parent', async () => {
    const adapter = makeRootReadAdapter('team-root-lazy');
    const fetched: string[] = [];
    const inner = (adapter as unknown as { getApiClient: () => Promise<Record<string, unknown>> }).getApiClient;
    (adapter as unknown as { getApiClient: () => Promise<Record<string, unknown>> }).getApiClient = async () => ({
      ...(await inner()),
      queryListEntriesPage: async ({ offset }: { listId: string; limit: number; offset: number }) =>
        offset > 0
          ? []
          : Array.from({ length: 5 }, (_, i) => ({
              entryId: `entry-${i}`,
              parentRecordId: `rec-${i}`,
              parentObjectId: 'companies',
              entryValues: {},
              createdAt: '2026-07-03T00:00:00Z',
            })),
      getRecord: async ({ recordId }: { objectId: string; recordId: string }) => {
        fetched.push(recordId);
        return { id: { record_id: recordId }, values: {} };
      },
    });
    const input = {
      position: attioMeta,
      fieldId: 'Companies',
      direction: 'outgoing' as const,
      nativeFilter: { kind: 'list', listId: 'hot-uuid' },
    };

    for await (const r of adapter.iterateRelated(input)) {
      expect(positionRecordId(r.position)).toBe('rec-0');
      break;
    }
    expect(fetched).toEqual(['rec-0']);

    // The paged contract hands back a whole page, so it hydrates all of it.
    fetched.length = 0;
    const page = await adapter.iterateRelatedPage(input);
    expect(page.items).toHaveLength(5);
    expect(fetched).toHaveLength(5);
  });

  it('iterateRelatedPage refuses a cursor it did not mint', async () => {
    const adapter = makeRootReadAdapter('team-root-badcursor');
    await expect(
      adapter.iterateRelatedPage(
        { position: attioMeta, fieldId: 'Hot Leads', direction: 'outgoing' },
        'not-an-offset',
      ),
    ).rejects.toThrow(/unrecognised page cursor/);
  });

  it('a READ over the parent-only Comment / File / List Entry types fails loudly at the root', async () => {
    const adapter = makeRootReadAdapter('team-root-writeonly');
    await expect(
      adapter.getRelated({ position: attioMeta, fieldId: 'Comment', direction: 'outgoing' }),
    ).rejects.toThrow(/cannot list comments from the root/);
    await expect(
      adapter.getRelated({ position: attioMeta, fieldId: 'File', direction: 'outgoing' }),
    ).rejects.toThrow(/cannot list files from the root/);
    await expect(
      adapter.getRelated({ position: attioMeta, fieldId: 'List Entry', direction: 'outgoing' }),
    ).rejects.toThrow(/generic list entries/);
  });
});

describe('AttioAdapter record-reference traversal (record → record)', () => {
  const person = makeStablePosition({
    adapterType: 'attio',
    recordType: 'People',
    recordId: 'person-1',
    data: {
      name: [{ value: 'Ada' }],
      parent_object: [{ target_object: 'companies', target_record_id: 'rec-9' }],
    },
  });

  it('names the edge by the attribute title, not Attio\'s api slug', async () => {
    const adapter = makeRootReadAdapter('team-recref-name');
    const people = await adapter.describe('People');
    const ref = people!.references.find((r) => r.fieldId === 'parent_object');
    // The slug stays the stable IDENTITY (fieldId / backingFields), but the
    // NAME an author types is the attribute's own title.
    expect(ref!.name).toBe('Company');
    expect(ref!.backingFields).toContain('parent_object');
  });

  it('follows the reference value to the target record, typed by the target object', async () => {
    const adapter = makeRootReadAdapter('team-recref-hit');
    const results = await adapter.getRelated({
      position: person,
      fieldId: 'Company',
      direction: 'outgoing',
    });
    expect(results).toHaveLength(1);
    expect(results[0].position.recordType).toBe('Companies');
    expect(positionRecordId(results[0].position)).toBe('rec-9');
    await expect(
      adapter.getFieldValue({ position: results[0].position, fieldId: 'Name' }),
    ).resolves.toBe('Acme');
  });

  it('an empty reference value is an empty traversal', async () => {
    const adapter = makeRootReadAdapter('team-recref-empty');
    const empty = makeStablePosition({
      adapterType: 'attio',
      recordType: 'People',
      recordId: 'person-2',
      data: { name: [{ value: 'Bo' }], parent_object: [] },
    });
    await expect(
      adapter.getRelated({ position: empty, fieldId: 'Company', direction: 'outgoing' }),
    ).resolves.toEqual([]);
  });

  it('an unpublished edge still drifts loudly instead of resolving', async () => {
    const adapter = makeRootReadAdapter('team-recref-miss');
    await expect(
      adapter.getRelated({ position: person, fieldId: 'Bogus Edge', direction: 'outgoing' }),
    ).rejects.toThrow(/not a known edge/);
  });
});

// ---------------------------------------------------------------------------
// Record-scoped attachable reads — the reads behind the published
// `record-[:Notes|Tasks|Comments]->` and `record-[:files]->` edges
// (d255f1016's loose end: these were published readable and THREW). Each is
// a real API scope per the OpenAPI spec: notes filter by parent_object +
// parent_record_id, tasks by linked_object + linked_record_id, comments ride
// GET /v2/threads (record- or entry-scoped; comments come inline on the
// thread), files ride GET /v2/files (object + record_id REQUIRED).
// ---------------------------------------------------------------------------

describe('AttioAdapter record-scoped attachable reads', () => {
  const company = makeStablePosition({
    adapterType: 'attio',
    recordType: 'Companies',
    recordId: 'rec-1',
    data: { name: [{ value: 'Acme' }] },
  });

  it('record-[:Notes]-> reads ONLY this record’s notes (the parent filters are sent)', async () => {
    const adapter = makeRootReadAdapter('team-rec-notes');
    const results = await adapter.getRelated({
      position: company,
      fieldId: 'Notes',
      direction: 'outgoing',
    });
    expect(results.map((r) => positionRecordId(r.position))).toEqual(['note-1']);
    expect(results[0].position.recordType).toBe('Note');
    await expect(
      adapter.getFieldValue({ position: results[0].position, fieldId: 'Title' }),
    ).resolves.toBe('First note');
  });

  it('record-[:Tasks]-> reads ONLY this record’s tasks (the linked filters are sent)', async () => {
    const adapter = makeRootReadAdapter('team-rec-tasks');
    const results = await adapter.getRelated({
      position: company,
      fieldId: 'Tasks',
      direction: 'outgoing',
    });
    expect(results.map((r) => positionRecordId(r.position))).toEqual(['task-1']);
    expect(results[0].position.recordType).toBe('Task');
    await expect(
      adapter.getFieldValue({ position: results[0].position, fieldId: 'Content' }),
    ).resolves.toBe('call Acme');
  });

  it('record-[:Comments]-> flattens the record’s threads and resolves the author to an email', async () => {
    const adapter = makeRootReadAdapter('team-rec-comments');
    const results = await adapter.getRelated({
      position: company,
      fieldId: 'Comments',
      direction: 'outgoing',
    });
    expect(results.map((r) => positionRecordId(r.position))).toEqual(['comment-1']);
    const position = results[0].position;
    expect(position.recordType).toBe('Comment');
    await expect(adapter.getFieldValue({ position, fieldId: 'Content' })).resolves.toBe(
      'Let’s close this',
    );
    await expect(adapter.getFieldValue({ position, fieldId: 'Author (email)' })).resolves.toBe(
      'ada@example.com',
    );
    await expect(adapter.getFieldValue({ position, fieldId: 'Thread ID' })).resolves.toBe(
      'thread-1',
    );
  });

  it('a list entry’s Comments edge scopes by the ENTRY (threads?entry_id&list)', async () => {
    const adapter = makeRootReadAdapter('team-entry-comments');
    const entry = makeStablePosition({
      adapterType: 'attio',
      recordType: 'List Entry',
      recordId: 'entry-1',
      data: {
        parent_record_id: 'rec-1',
        parent_object: 'companies',
        list_id: 'hot-uuid',
      },
    });
    const results = await adapter.getRelated({
      position: entry,
      fieldId: 'Comments',
      direction: 'outgoing',
    });
    expect(results.map((r) => positionRecordId(r.position))).toEqual(['comment-2']);
    // A non-member author (api-token) reads as a null email, never an error.
    await expect(
      adapter.getFieldValue({ position: results[0].position, fieldId: 'Author (email)' }),
    ).resolves.toBeNull();
  });

  it('a list entry’s Notes edge reads its PARENT record’s notes', async () => {
    const adapter = makeRootReadAdapter('team-entry-notes');
    const entry = makeStablePosition({
      adapterType: 'attio',
      recordType: 'List Entry',
      recordId: 'entry-1',
      data: {
        parent_record_id: 'rec-1',
        parent_object: 'companies',
        list_id: 'hot-uuid',
      },
    });
    const results = await adapter.getRelated({
      position: entry,
      fieldId: 'Notes',
      direction: 'outgoing',
    });
    expect(results.map((r) => positionRecordId(r.position))).toEqual(['note-1']);
  });

  it('record-[:files]-> unions attribute-envelope files with GET /v2/files, deduped', async () => {
    const adapter = makeRootReadAdapter('team-rec-files');
    const withEnvelopeFile = makeStablePosition({
      adapterType: 'attio',
      recordType: 'Companies',
      recordId: 'rec-1',
      data: {
        pitch_deck: [
          {
            file_id: 'file-attr-1',
            file_url: 'https://cdn/f1',
            name: 'pitch.pdf',
            content_type: 'application/pdf',
          },
        ],
      },
    });
    const results = await adapter.getRelated({
      position: withEnvelopeFile,
      fieldId: 'Files',
      direction: 'outgoing',
    });
    const names = await Promise.all(
      results.map((r) => adapter.getFieldValue({ position: r.position, fieldId: 'Name' })),
    );
    expect(names.sort()).toEqual(['attached.pdf', 'pitch.pdf']);
  });
});


// ---------------------------------------------------------------------------
// `Lists` is ONE polymorphic edge with a member per joinable list, and
// narrowing it reaches the SAME node the named per-list edge reaches.
//
// Asserted because both halves fail SILENTLY: a member minted under the wrong
// `recordType` is simply never matched (`membersOf` gates on it), and narrowing
// then no-ops rather than erroring.
//
// ---------------------------------------------------------------------------

describe('AttioAdapter `Lists` narrowing', () => {
  const companies = {
    adapterType: 'attio',
    recordType: 'Companies',
    identity: { kind: 'unstable' as const, data: undefined },
  };

  it('offers a member per joinable list, addressed by the EDGE name', async () => {
    const adapter = makeRootReadAdapter('team-lists-members');
    const hop = await adapter.edgesFrom(companies);

    const members = Object.entries(hop!.targetPositions ?? {}).filter(
      ([, p]) => p.recordType === ATTIO_LISTS_EDGE,
    );
    expect(members.map(([, p]) => (p.identity.data as { Name: string }).Name)).toEqual([
      'Hot Leads',
    ]);
    // Keyed by list id, NOT by a reference fieldId — that difference is what
    // makes it a member rather than the edge's own address.
    expect(members.map(([key]) => key)).toEqual(['list:hot-uuid']);
    expect(hop!.descriptor.references.map((r) => r.fieldId)).not.toContain('list:hot-uuid');
  });

  it('the per-list NAMED edge is writable — a record supplies the parent link', async () => {
    const adapter = makeRootReadAdapter('team-lists-writable');
    const hop = await adapter.edgesFrom(companies);
    const named = hop!.descriptor.references.find((r) => r.fieldId === 'Hot Leads');
    expect(named?.writable).toBe(true);
  });

  it('standing on a narrowed member lands on the concrete list, as naming it does', async () => {
    const adapter = makeRootReadAdapter('team-lists-narrowed');
    const hop = await adapter.edgesFrom(companies);
    const member = Object.values(hop!.targetPositions ?? {}).find(
      (p) => p.recordType === ATTIO_LISTS_EDGE,
    );

    const narrowed = await adapter.edgesFrom(member!);
    const named = await adapter.edgesFrom({
      adapterType: 'attio',
      recordType: 'Hot Leads',
      identity: { kind: 'unstable' as const, data: undefined },
    });

    expect(narrowed!.descriptor.displayName).toBe('Hot Leads');
    // One relationship, two spellings — never two different claims.
    expect(narrowed!.descriptor).toEqual(named!.descriptor);
  });
});

// ---------------------------------------------------------------------------
// A reference attribute that holds one record answers the record it holds NOW.
// The engine fails a run when an edge declared `'one'` answers two, so the
// handler answers every ACTIVE entry (Attio stamps a value that no longer
// holds with `active_until`) and never cuts to "the first".
// ---------------------------------------------------------------------------

describe('AttioAdapter — a single valued record reference answers its active entries', () => {
  function makeReferenceAdapter(teamId: string): AttioAdapter {
    const adapter = new AttioAdapter(testHost(teamId));
    const fakeClient = {
      listObjects: async () => [
        { id: 'obj-people', name: 'People', singular: 'Person', slug: 'people' },
        { id: 'obj-companies', name: 'Companies', singular: 'Company', slug: 'companies' },
      ],
      listLists: async () => [],
      listAttributes: async () => [refAttr('company', 'obj-companies', false)],
      getRecord: async (args: { recordId: string }) => ({ id: { record_id: args.recordId }, values: {} }),
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
    return adapter;
  }

  const entry = (id: string, until: string | null) => ({
    target_object: 'companies',
    target_record_id: id,
    active_from: '2026-01-01T00:00:00.000Z',
    active_until: until,
  });

  async function answered(teamId: string, value: unknown): Promise<string[]> {
    const adapter = makeReferenceAdapter(teamId);
    const person = makeStablePosition({ adapterType: 'attio', recordType: 'People', recordId: 'person-1', data: { company: value } });
    const results = await (adapter as unknown as {
      getRecordReferenceTargets(input: { position: SourcePosition; edgeId: string }): Promise<{ position: SourcePosition }[] | undefined>;
    }).getRecordReferenceTargets({ position: person, edgeId: 'company' });
    return (results ?? []).flatMap((r) => positionRecordId(r.position) ?? []);
  }

  it('one active entry answers that record', async () => {
    expect(await answered('team-ref-one', [entry('comp-1', null)])).toEqual(['comp-1']);
  });

  it('one active and one historic entry answers the active one', async () => {
    expect(await answered('team-ref-hist', [entry('comp-old', '2026-06-01T00:00:00.000Z'), entry('comp-now', null)])).toEqual(['comp-now']);
  });

  it('no entry answers none', async () => {
    expect(await answered('team-ref-none', [])).toEqual([]);
    expect(await answered('team-ref-null', null)).toEqual([]);
  });

  it('only historic entries answer none', async () => {
    expect(await answered('team-ref-allold', [entry('comp-old', '2026-06-01T00:00:00.000Z')])).toEqual([]);
  });

  it('two active entries answer both, so the engine fails the run by name', async () => {
    expect(await answered('team-ref-two', [entry('comp-1', null), entry('comp-2', null)])).toEqual(['comp-1', 'comp-2']);
  });
});

// ---------------------------------------------------------------------------
// 0.17 tests a list field by membership (`List.includes(c.Categories, "Lead")`,
// sent as `contains` with the field on the left) where 0.16 wrote
// `c.Categories == "Lead"`; an older core still sends `"Lead" IN c.Categories`,
// `in` with the literal on the left and the field (an `edge_property`) on the
// right. Attio must receive the same request for each.
// ---------------------------------------------------------------------------

describe('AttioAdapter.translateFilter — membership of a multiselect keeps the pushed filter', () => {
  function makeMembershipAdapter(): AttioAdapter {
    const adapter = new AttioAdapter(testHost('team-membership'));
    const fakeClient = {
      listObjects: async () => [{ id: 'companies', name: 'Company', singular: 'Company', slug: 'companies' }],
      listLists: async () => [],
      listAttributes: async () => [
        { id: 'a-cats', name: 'Categories', type: 'select', apiSlug: 'categories', isWritable: true, isRequired: false, isMulti: true },
        { id: 'a-stage', name: 'Stage', type: 'select', apiSlug: 'stage', isWritable: true, isRequired: false, isMulti: false },
        // Attio reports a company's domains as a multiselect attribute.
        { id: 'a-domains', name: 'Domains', type: 'domain', apiSlug: 'domains', isWritable: true, isRequired: false, isMulti: true },
        { id: 'a-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false },
      ],
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
    return adapter;
  }
  const field = (propertyTypeId: string) => ({ type: 'edge_property', propertyTypeId, fieldOnly: true }) as const;
  const text = (value: unknown) => ({ type: 'static', value }) as const;
  const translate = (expression: unknown) =>
    makeMembershipAdapter().translateFilter({ expression: expression as never, entityType: 'Company' });

  it('sends the request `==` sent for the value-on-the-left wire form `"Lead" IN c.Categories` (older cores), with nothing left over', async () => {
    const written = await translate({ type: 'compare', op: 'eq', left: field('Categories'), right: text('Lead') });
    const membership = await translate({ type: 'compare', op: 'in', left: text('Lead'), right: field('Categories') });
    expect(written.native).toEqual({ kind: 'records', filter: { categories: { $eq: 'Lead' } } });
    expect(membership.native).toEqual(written.native);
    expect(membership.residual).toBeNull();
  });

  it('pushes the membership conjunct and keeps the other conjuncts for the engine', async () => {
    const gt = { type: 'compare', op: 'gt', left: field('Stage'), right: text(5) };
    const result = await translate({
      type: 'logical',
      op: 'and',
      operands: [{ type: 'compare', op: 'in', left: text('Lead'), right: field('Categories') }, gt],
    });
    expect(result.native).toEqual({ kind: 'records', filter: { categories: { $eq: 'Lead' } } });
    expect(result.residual).toEqual(gt);
  });

  it('sends the same request for `List.includes(c.Categories, "Lead")` (op contains, field left)', async () => {
    const membership = await translate({ type: 'compare', op: 'in', left: text('Lead'), right: field('Categories') });
    const includes = await translate({ type: 'compare', op: 'contains', left: field('Categories'), right: text('Lead') });
    expect(includes.native).toEqual({ kind: 'records', filter: { categories: { $eq: 'Lead' } } });
    expect(includes.native).toEqual(membership.native);
    expect(includes.residual).toBeNull();
  });

  it('sends the same request for `contains` and `in` on Domains', async () => {
    const membership = await translate({ type: 'compare', op: 'in', left: text('acme.com'), right: field('Domains') });
    const includes = await translate({ type: 'compare', op: 'contains', left: field('Domains'), right: text('acme.com') });
    expect(includes.native).toEqual({ kind: 'records', filter: { domains: { domain: { $eq: 'acme.com' } } } });
    expect(includes.native).toEqual(membership.native);
    expect(includes.residual).toBeNull();
  });

  it('pushes `contains` beside another conjunct and keeps the other for the engine', async () => {
    const gt = { type: 'compare', op: 'gt', left: field('Stage'), right: text(5) };
    const result = await translate({
      type: 'logical',
      op: 'and',
      operands: [gt, { type: 'compare', op: 'contains', left: field('Categories'), right: text('Lead') }],
    });
    expect(result.native).toEqual({ kind: 'records', filter: { categories: { $eq: 'Lead' } } });
    expect(result.residual).toEqual(gt);
  });

  it('leaves `NOT` around `contains` to the engine', async () => {
    const expression = {
      type: 'not',
      expression: { type: 'compare', op: 'contains', left: field('Categories'), right: text('Lead') },
    };
    const result = await translate(expression);
    expect(result.native).toEqual({ kind: 'all' });
    expect(result.residual).toEqual(expression);
  });

  it('declares `contains` for fields that hold several values and for text', async () => {
    const co = await makeMembershipAdapter().describe('Company');
    const operators = (id: string) => co!.fields.find((f) => f.fieldId === id)?.capability?.filterOperators;
    expect(operators('categories')).toEqual(['eq', 'neq', 'in', 'contains']);
    expect(operators('domains')).toContain('contains');
    expect(operators('stage')).toEqual(['eq', 'neq', 'in']);
    expect(operators('name')).toContain('contains');
  });

  it('leaves `contains` on a text attribute (a substring test) to the engine', async () => {
    const expression = { type: 'compare', op: 'contains', left: field('Name'), right: text('ac') };
    const result = await translate(expression);
    expect(result.native).toEqual({ kind: 'all' });
    expect(result.residual).toEqual(expression);
  });

  it('leaves membership in a field that is not multiselect to the engine, as before', async () => {
    const expression = { type: 'compare', op: 'in', left: text('a'), right: field('Stage') };
    const result = await translate(expression);
    expect(result.native).toEqual({ kind: 'all' });
    expect(result.residual).toEqual(expression);
  });

  it('leaves a field in a list of literals to the engine, as before', async () => {
    const expression = {
      type: 'compare',
      op: 'in',
      left: field('Stage'),
      right: { type: 'list', elements: [text('a'), text('b')] },
    };
    const result = await translate(expression);
    expect(result.native).toEqual({ kind: 'all' });
    expect(result.residual).toEqual(expression);
  });

  // What reaches a program is what Attio answers for the pushed filter, then
  // what the engine keeps of it by the residual. These rows play both: a
  // small Attio (`$eq` on a multiselect holds the option; `$or`, `$and`) and
  // the engine's own test of the WHERE over what came back.
  const companies = [
    { id: 'lead', categories: ['Lead'] },
    { id: 'customer', categories: ['Customer'] },
    { id: 'both', categories: ['Lead', 'Partner'] },
    { id: 'partner', categories: ['Partner'] },
    { id: 'none', categories: [] as string[] },
  ];
  type Company = (typeof companies)[number];
  const attioHolds = (company: Company, filter: unknown): boolean => {
    if (filter === null || typeof filter !== 'object') return true;
    return Object.entries(filter as Record<string, unknown>).every(([key, value]) => {
      if (key === '$or') return (value as unknown[]).some((branch) => attioHolds(company, branch));
      if (key === '$and') return (value as unknown[]).every((branch) => attioHolds(company, branch));
      if (key === 'categories') return company.categories.includes((value as { $eq: string }).$eq);
      throw new Error(`this small Attio cannot answer ${key}`);
    });
  };
  const answered = (native: unknown): Company[] => {
    const pushed = native as { kind: string; filter?: unknown };
    return pushed.kind === 'all' ? companies : companies.filter((c) => attioHolds(c, pushed.filter));
  };
  const ids = (rows: Company[]) => rows.map((c) => c.id);

  it('leaves `NOT List.includes(c.Categories, "Lead")` to the engine, which keeps every company without Lead', async () => {
    const expression = { type: 'not', expression: { type: 'compare', op: 'contains', left: field('Categories'), right: text('Lead') } };
    const result = await translate(expression);
    expect(result.native).toEqual({ kind: 'all' });
    expect(result.residual).toEqual(expression);
    const kept = answered(result.native).filter((c) => !c.categories.includes('Lead'));
    expect(ids(kept)).toEqual(['customer', 'partner', 'none']);
  });

  it('pushes an OR of two memberships as Attio\'s $or, so Attio answers exactly the companies holding either', async () => {
    const either = {
      type: 'logical',
      op: 'or',
      operands: [
        { type: 'compare', op: 'contains', left: field('Categories'), right: text('Lead') },
        { type: 'compare', op: 'in', left: text('Customer'), right: field('Categories') },
      ],
    };
    const result = await translate(either);
    expect(result.native).toEqual({ kind: 'records', filter: { $or: [{ categories: { $eq: 'Lead' } }, { categories: { $eq: 'Customer' } }] } });
    expect(result.residual).toBeNull();
    expect(ids(answered(result.native))).toEqual(['lead', 'customer', 'both']);
  });

  it('pushes an OR of memberships beside another membership as Attio\'s $and, and keeps what it cannot push', async () => {
    const gt = { type: 'compare', op: 'gt', left: field('Stage'), right: text(5) };
    const expression = {
      type: 'logical',
      op: 'and',
      operands: [
        { type: 'compare', op: 'contains', left: field('Categories'), right: text('Partner') },
        {
          type: 'logical',
          op: 'or',
          operands: [
            { type: 'compare', op: 'contains', left: field('Categories'), right: text('Lead') },
            { type: 'compare', op: 'contains', left: field('Categories'), right: text('Customer') },
          ],
        },
        gt,
      ],
    };
    const result = await translate(expression);
    expect(result.native).toEqual({
      kind: 'records',
      filter: { $and: [{ categories: { $eq: 'Partner' } }, { $or: [{ categories: { $eq: 'Lead' } }, { categories: { $eq: 'Customer' } }] }] },
    });
    expect(result.residual).toEqual(gt);
    expect(ids(answered(result.native))).toEqual(['both']);
  });

  it('leaves an OR with a branch Attio cannot answer to the engine whole', async () => {
    const expression = {
      type: 'logical',
      op: 'or',
      operands: [
        { type: 'compare', op: 'contains', left: field('Categories'), right: text('Lead') },
        { type: 'compare', op: 'gt', left: field('Stage'), right: text(5) },
      ],
    };
    const result = await translate(expression);
    expect(result.native).toEqual({ kind: 'all' });
    expect(result.residual).toEqual(expression);
  });
});

describe('AttioAdapter.translateFilter — a null or empty literal is never pushed as membership', () => {
  const adapterOver = () => {
    const adapter = new AttioAdapter(testHost('team-null-member'));
    const fakeClient = {
      listObjects: async () => [{ id: 'companies', name: 'Company', singular: 'Company', slug: 'companies' }],
      listLists: async () => [],
      listAttributes: async () => [
        { id: 'a-cats', name: 'Categories', type: 'select', apiSlug: 'categories', isWritable: true, isRequired: false, isMulti: true },
        { id: 'a-name', name: 'Name', type: 'text', apiSlug: 'name', isWritable: true, isRequired: false, isMulti: false },
        { id: 'a-ppl', name: 'Contacts', type: 'record-reference', apiSlug: 'contacts', isWritable: true, isRequired: false, isMulti: true, relationshipObjectId: 'people' },
      ],
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
    return adapter;
  };
  const field = (propertyTypeId: string) => ({ type: 'edge_property', propertyTypeId, fieldOnly: true }) as const;
  const literal = (value: unknown) => ({ type: 'static', value }) as const;

  it.each([
    ['contains', null],
    ['contains', ''],
    ['in', null],
    ['in', ''],
  ] as const)('%s with %j sends nothing for that conjunct and still pushes the rest', async (op, value) => {
    const membership = op === 'contains'
      ? { type: 'compare', op, left: field('Categories'), right: literal(value) }
      : { type: 'compare', op, left: literal(value), right: field('Categories') };
    const name = { type: 'compare', op: 'eq', left: field('Name'), right: literal('Acme') };
    const result = await adapterOver().translateFilter({ expression: { type: 'logical', op: 'and', operands: [membership, name] } as never, entityType: 'Company' });
    expect(result.native).toEqual({ kind: 'records', filter: { name: { $eq: 'Acme' } } });
    expect(result.residual).toEqual(membership);
  });

  it.each([
    ['contains', null],
    ['in', ''],
  ] as const)('%s with %j alone pushes nothing', async (op, value) => {
    const membership = op === 'contains'
      ? { type: 'compare', op, left: field('Categories'), right: literal(value) }
      : { type: 'compare', op, left: literal(value), right: field('Categories') };
    const result = await adapterOver().translateFilter({ expression: membership as never, entityType: 'Company' });
    expect(result.native).toEqual({ kind: 'all' });
  });
});

describe('AttioAdapter.translateFilter — a multi valued record reference is an edge, so membership on it is not pushed', () => {
  it('sends nothing for contains and in on a record reference', async () => {
    const adapter = new AttioAdapter(testHost('team-ref-member'));
    const fakeClient = {
      listObjects: async () => [{ id: 'companies', name: 'Company', singular: 'Company', slug: 'companies' }],
      listLists: async () => [],
      listAttributes: async () => [{ id: 'a-ppl', name: 'Contacts', type: 'record-reference', apiSlug: 'contacts', isWritable: true, isRequired: false, isMulti: true, relationshipObjectId: 'people' }],
    } as unknown as Awaited<ReturnType<typeof import('../api_client').getAttioClient>>;
    (adapter as unknown as { getApiClient: () => Promise<typeof fakeClient> }).getApiClient = async () => fakeClient;
    const field = { type: 'edge_property', propertyTypeId: 'Contacts', fieldOnly: true } as const;
    const value = { type: 'static', value: 'rec-1' } as const;
    for (const expression of [{ type: 'compare', op: 'contains', left: field, right: value }, { type: 'compare', op: 'in', left: value, right: field }]) {
      expect((await adapter.translateFilter({ expression: expression as never, entityType: 'Company' })).native).toEqual({ kind: 'all' });
    }
  });
});
