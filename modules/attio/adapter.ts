// Attio adapter — implements the translation-graph Adapter contract for Attio
// as both source and target. Lazy-loads team credentials from
// external_service_credentials and constructs the API client on first use.
//
// Scope (v0): introspection (listEntryPoints + describe), entity resolution against
// linked_objects, record reads/writes. Snapshot/poll/changes-feed and
// getRelated are deferred — declared in their absence so the engine fails
// loudly when something not-yet-built is invoked.

import { LRUCache } from 'lru-cache';

import type { EnsureEdgeSubscriptionInput, RemoveEdgeSubscriptionInput } from 'module-kit';
import type { ModuleFileStreams } from 'module-kit/define';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import type { ArrivalsCapability, AwaitHead, AwaitKey } from 'engine-contracts';
import type { AttioRecord } from './api_client';
import { extractAttioValue, optionTitle, type AttioAttribute } from './attributes';
import {
  ATTIO_CHANGES_EDGE,
  ATTIO_RECORD_EVENTS,
  changeArrivals,
  changeEntryPoint,
  changeFieldOf,
  changesEdge,
  describeChange,
  objectOfChangeType,
  type ChangeArrival,
  type ChangedObject,
} from './changes';
import type { TriggerEvent } from 'movement-engine/public/inbound';
import type { SnapshotInput } from 'movement-engine/public/adapter';
import type {
  AdapterManifest,
  DeleteInput,
  DeleteResult,
  EventSubscriptionRegistration,
  FilterTranslationResult,
  GetFieldValueInput,
  FileRef,
  GetRelatedInput,
  LinkRecordsInput,
  LinkRecordsResult,
  UnlinkRecordsInput,
  UnlinkRecordsResult,
  RelatedPage,
  RelatedResult,
  ResolveEntityInput,
  ResolveEntityResult,
  ReadInput,
  ResolveFileRefResult,
  UpdateInput,
  UpdateResult,
  WriteInput,
  WriteResult,
  LinkedObjectCandidate,
} from 'movement-engine/public/adapter';
import type { UniquenessConstraints } from 'movement-engine/public/adapter-support';

import type { Expression } from 'engine-contracts/expression/expression';
import { logger } from 'movement-engine/public/log';

import {
  attioCredsParser,
  attioFileTooLarge,
  getAttioClient,
  type AttioUploadFile,
} from './api_client';




import { fileHandle, isFileValue, iterateRelatedPages, ownedFileSource, writeParentLinks, type ParentAssociation } from 'engine-contracts/adapter';
import { BaseAdapter } from 'module-kit/adapter/base';
import { stubTargetOf, type EdgesFromResult } from 'engine-contracts/adapter';
import { uniformWalk } from 'module-kit/adapter/hop';
import { UPDATE_NOT_FOUND, isHttp404 } from 'module-kit/adapter/not_found';
import { naturalName } from 'module-kit/adapter/name_resolution';


import {
  ADAPTER_META_TYPE_ID,
  META_RECORD_TYPE,
  isStablePosition,
  makeStablePosition,
  makeUnstablePosition,
  positionData,
  positionRecordId,
  type SchemaEntryPoint,
  type SchemaFieldDescriptor,
  type SchemaFieldKind,
  type SchemaReferenceDescriptor,
  type SchemaTypeDescriptor,
  type SourcePosition,
} from 'movement-engine/public/catalog';

import type { EdgeCapability, FieldCapability } from 'engine-contracts/expression/expression';

/** Stable adapter identifier. Matches `MutationContext.source.adapterType`. */
export { ATTIO_ADAPTER_TYPE } from './types';
import { ATTIO_ADAPTER_TYPE } from './types';

/**
 * Synthetic schema constants for modeling Attio lists as first-class
 * entities in the source graph. Lists are the natural way to scope
 * snapshots ("all companies in this list"); modeling them as nodes with a
 * record→list edge lets that scope be expressed via the uniform expression
 * language (`EXISTS(-[__list_membership where list.name = 'X']->)`)
 * instead of a canned adapter-specific predicate.
 */
export const ATTIO_LIST_TYPE_ID = 'attio:list';
export const ATTIO_LIST_MEMBERSHIP_FIELD = '__list_membership';
/** The REQUIRED body field that names the target list on a
 *  `write <record>-[:Lists]->`. Published as a write-only `enum` whose options
 *  are the workspace's list names (from the warm `/v2/lists` catalog), so a
 *  typo'd list dies at the checker (`MOV_ENUM_UNKNOWN_VALUE` + did-you-mean)
 *  and a missing value is the checker's required-field error — a create NAMES
 *  its target (it doesn't filter it with a WHERE, which the engine drops before
 *  the adapter runs). */
export const ATTIO_LIST_NAME_FIELD = 'listName';

/** The polymorphic edge from a record to the lists it can join. Its NAME is
 *  what its members are addressed by (`membersOf` matches a member position's
 *  `recordType` against the edge name), so it is a constant rather than a
 *  literal repeated at both ends. */
export const ATTIO_LISTS_EDGE = 'Lists';

/**
 * Per-object list-membership write target. Each object's `Lists` edge lands on
 * ITS OWN membership type, so the `listName` enum + discriminated variants are
 * filtered to the lists THAT object can join (layer 12: honest by construction —
 * a list a record can't join is not representable, never a filter step that can
 * be skipped). The generic `ATTIO_LIST_TYPE_ID` stays for the event edge only.
 * The id carries the object's slug (the key `parentObjectSlugs` are stated in);
 * the display name mirrors Affinity's `<Thing> List`.
 */
export const ATTIO_LIST_MEMBERSHIP_PREFIX = 'attio:list-membership:';
function listMembershipTypeId(obj: { slug: string | null; id: string }): string {
  return ATTIO_LIST_MEMBERSHIP_PREFIX + (obj.slug ?? obj.id);
}
function listMembershipDisplayName(obj: { name: string }): string {
  return `${obj.name} List`;
}

import { ATTIO_MANIFEST } from './manifest';
import { DEFAULT_JUDGE_CANDIDATES, DEFAULT_SCHEMA_CACHE_SECONDS } from './settings';
export { ATTIO_MANIFEST };

/** Synthetic target-type ids for the non-record meta-edges above.
 *  Adapter-internal — mirrored in the schema descriptor and consumed
 *  by `getRelated` when materializing positions. */
export const ATTIO_TASK_TYPE_ID = 'attio:task';
export const ATTIO_NOTE_TYPE_ID = 'attio:note';
export const ATTIO_COMMENT_TYPE_ID = 'attio:comment';
export const ATTIO_LIST_ENTRY_TYPE_ID = 'attio:list_entry';
/** Synthetic target type for the `files` reference — one position per
 *  file-shaped value scanned out of a record's attribute envelope. Each
 *  position's `File` field returns a `FileRef` descriptor `resolveFileRef`
 *  redeems from Attio (symmetric with the file-on-write path). */
export const ATTIO_FILE_TYPE_ID = 'attio:file';
/** Outgoing reference name a record publishes for its attached files —
 *  `record-[:Files]->.\`File\``. The reference `fieldId` IS the read currency,
 *  so it doubles as the `getRelated` edge id. Mirrors slack's `Files` edge. */
export const ATTIO_FILES_REFERENCE = 'files';
/** Its NATURAL name — Title Case, the one convention across every adapter
 *  surface (Affinity publishes the same concept as `Files`). */
export const ATTIO_FILES_REFERENCE_NAME = 'Files';

/**
 * System entry metadata fields on an Attio list entry — distinct from
 * the list's *custom* attributes (`/v2/lists/<id>/attributes`), which
 * never include these. `created_at` ("Added to list at") is the moment
 * the record was added to the list. It is read-only (the system stamps
 * it) but perfectly READABLE — so it's a valid `within` recency key. We
 * surface it on every per-list synthetic type and on the generic
 * list-entry meta type. The slug matches what the `/v2/lists/<id>/
 * entries/query` filter API accepts, so a `within` filter built off it
 * is dispatch-correct.
 */
// list-entry `within` recency key
const ATTIO_ENTRY_ADDED_AT_SLUG = 'created_at';
const ATTIO_ENTRY_SYSTEM_DATE_FIELDS: SchemaFieldDescriptor[] = [
  {
    fieldId: ATTIO_ENTRY_ADDED_AT_SLUG,
    displayName: 'Added to list at',
    kind: 'date',
    writable: false,
    required: false,
    cardinality: 'one',
    capability: attioFieldCapability('date', false),
  },
];

/**
 * System metadata date on an Attio *record* (an object type's row) —
 * distinct from the object's custom attributes (`/v2/objects/<id>/
 * attributes`). Attio stamps `created_at` on every record at creation;
 * it is read-only but perfectly READABLE, so it's a valid `within`
 * recency key (e.g. "don't make a new Deal if one already exists in the
 * last 6 months"). The object-attributes endpoint does not reliably
 * surface it as a regular attribute, so — mirroring the list-entry
 * `Added to list at` fix — we inject it onto every record descriptor.
 * The slug `created_at` is what the `/v2/objects/<id>/records/query`
 * filter API accepts, so a `within` filter built off it is
 * dispatch-correct.
 */
// object `within` recency key
const ATTIO_RECORD_CREATED_AT_SLUG = 'created_at';
const ATTIO_RECORD_SYSTEM_DATE_FIELDS: SchemaFieldDescriptor[] = [
  {
    fieldId: ATTIO_RECORD_CREATED_AT_SLUG,
    displayName: 'Created At',
    kind: 'date',
    writable: false,
    required: false,
    cardinality: 'one',
    capability: attioFieldCapability('date', false),
  },
];

/**
 * Adapter-internal native filter — the result of `translateFilter` over a
 * user-authored filter Expression. The framework treats it as opaque
 * (`unknown` on the SnapshotInput.filter field); only this adapter knows
 * how to interpret it.
 *
 * - `all`: no filter — enumerate every record of the entry's object type
 * - `list`: enumerate records belonging to a specific Attio list (by id)
 *
 * New patterns get added here as `translateFilter` learns to recognize
 * more expression shapes.
 */
type AttioNativeFilter =
  | { kind: 'all' }
  | { kind: 'list'; listId: string }
  // A records-query filter body (`{slug: {$eq: v}, …}`) pushed from a hop
  // WHERE so the collection snapshot hits Attio's filtered query API instead of
  // paging every record (chunk 7). The engine still satisfies the full
  // predicate via the shared unit, so this only ever needs to NOT under-fetch.
  | { kind: 'records'; filter: Record<string, unknown> };

const SNAPSHOT_PAGE_SIZE = 500;

/** A page whose items may be produced lazily, as they are read. */
interface LazyRelatedPage {
  items: Iterable<RelatedResult> | AsyncIterable<RelatedResult>;
  nextCursor?: number;
}

/** One page of a snapshot; `events` may be lazy (list entries hydrate their
 *  parent record per event read). */
interface SnapshotPage {
  events: Iterable<TriggerEvent> | AsyncIterable<TriggerEvent>;
  nextOffset?: number;
}

/** Where the next snapshot page starts, given this page's offset and size —
 *  absent once a short page says the collection is exhausted. */
/** A value holds from its `active_from` (unset: from always) until its
 *  `active_until` (unset: for ever), the start inclusive and the end exclusive,
 *  so a scheduled replacement — one entry ending at T, the next starting at T —
 *  never holds two at once. A bound that cannot be read as a time is taken as
 *  not holding. */
function activeNow(entry: { active_from?: unknown; active_until?: unknown }): boolean {
  const now = Date.now();
  const from = entry.active_from;
  if (from !== null && from !== undefined) {
    const start = typeof from === 'string' ? Date.parse(from) : Number.NaN;
    if (!Number.isFinite(start) || start > now) return false;
  }
  const until = entry.active_until;
  if (until === null || until === undefined) return true;
  const end = typeof until === 'string' ? Date.parse(until) : Number.NaN;
  return Number.isFinite(end) && end > now;
}

function nextSnapshotOffset(offset: number, pageLength: number): { nextOffset?: number } {
  return pageLength < SNAPSHOT_PAGE_SIZE ? {} : { nextOffset: offset + pageLength };
}

/** The offset an `iterateRelatedPage` cursor names. Attio's cursor is the
 *  record offset it minted; anything else did not come from this adapter. */
function attioPageOffset(cursor: unknown): number {
  if (cursor === undefined || cursor === null) return 0;
  if (typeof cursor === 'number' && Number.isInteger(cursor) && cursor >= 0) return cursor;
  throw new Error(`AttioAdapter.iterateRelatedPage: unrecognised page cursor ${JSON.stringify(cursor)}.`);
}
/** GET /v2/notes caps `limit` at 50 (unlike tasks' 500). */
const NOTES_PAGE_SIZE = 50;
/** GET /v2/threads caps `limit` at 50, same as notes. */
const THREADS_PAGE_SIZE = 50;

const META_ENTRY_POINTS: readonly SchemaEntryPoint[] = [
  {
    typeId: ATTIO_LIST_ENTRY_TYPE_ID,
    displayName: 'List Entry',
    labelTemplate: 'List Entry — {listId}',
    // Read-only: the legacy generic list-entry type was published
    // writable while its create threw "not yet implemented". List writes
    // are covered by the dynamic PER-LIST entry types above — author
    // against those; this type remains for reads/traversal only.
    writable: false,
    // A GENERIC list entry has no root read — "which list?" has no answer
    // from the meta node. The PER-LIST entries above carry the real root
    // reads; this type stays traversable (webhook event's `Entry` edge)
    // via the derived position.
    readable: false,
  },
  // Records OWN their tasks and notes — the natural CRM graph is objects +
  // event, and a task/note hangs off the record it belongs to. The API's
  // workspace-wide GET /v2/tasks + GET /v2/notes is API-SHAPE, which rule 0
  // reverses: access lives where access is real, on the record edge. Both
  // are reached AND created via `record-[:Tasks]->` / `record-[:Notes]->`
  // (ATTACHABLE_TO_RECORDS, creatable). No root promise; a read that still
  // arrives at the old root redirects loudly (relatedPageFromMeta).
  // (The low-level createRecord still tolerates a parentless task — the
  // Attio API allows it — but the SURFACE no longer offers a root task
  // create; every edge write supplies its record parent.)
  { typeId: ATTIO_TASK_TYPE_ID, displayName: 'Task', writable: false, readable: false },
  { typeId: ATTIO_NOTE_TYPE_ID, displayName: 'Note', writable: false, readable: false },
  // Comment is reachable ONLY through its record: no list-comments
  // endpoint (threads scope to a record or entry), and a parentless
  // create throws — reads AND writes both live on the record
  // (`record-[:Comments]->`). No root promise at all (rule 0).
  { typeId: ATTIO_COMMENT_TYPE_ID, displayName: 'Comment', writable: false, readable: false },
  // Lists live under their PARENT OBJECT (rule 0: a list is created with
  // one required parent object — single-parent in practice, however
  // workspace-wide GET /v2/lists is). Reached via `record-[:Lists]->`;
  // the root offers nothing.
  { typeId: ATTIO_LIST_TYPE_ID, displayName: 'List', writable: false, readable: false },
  // File exists only on its record (GET /v2/files REQUIRES object +
  // record_id; upload attaches to a record) — reads and writes both live
  // on `record-[:Files]->`. No root promise (rule 0).
  { typeId: ATTIO_FILE_TYPE_ID, displayName: 'File', writable: false, readable: false },
];

/** The type names the module knows from its objects alone (each object, its
 *  change type and its list membership type, and the fixed types): never a
 *  list's name, so resolving one needs no read of the lists. */
function fixedTypeNames(objects: readonly ChangedObject[]): Set<string> {
  const names = new Set<string>();
  for (const entry of META_ENTRY_POINTS) names.add(entry.typeId).add(entry.displayName);
  for (const obj of objects) {
    names.add(obj.name).add(listMembershipTypeId(obj)).add(listMembershipDisplayName(obj));
    const change = changeEntryPoint(obj);
    names.add(change.typeId).add(change.displayName);
  }
  return names;
}

type AttioApiClient = Awaited<ReturnType<typeof getAttioClient>>;

/**
 * In-memory lookup catalog for Attio objects, keyed by team.
 * Populated as a side effect of `warmObjects`; consumed by a future
 * `narrowReferenceType` (kept warm so narrowing needs no per-call API
 * round trip) and by `describeOpaqueId` for object-id → name resolution.
 * The contract relies on the catalog being warmed before narrowing is
 * invoked — engine paths reach this via `describe(typeId)` first.
 */
type AttioObjectInfo = ChangedObject;
const objectCatalogCache = new LRUCache<string, Map<string, AttioObjectInfo>>({
  max: 50,
});

/**
 * Per-team list catalog keyed by team. Populated as a side effect of
 * `warmLists`; consumed by `describe` (lazy per-list field fetch),
 * `getRelated` (per-list traversal), and `createRecord` (per-list
 * child writes) — all of which need to map a list name back to its
 * id + parent_object without firing another `/v2/lists` call.
 */
type AttioListInfo = {
  id: string;
  name: string;
  /** Object slugs this list scopes to. Empty list means the list is
   *  unscoped or Attio omitted the field. */
  parentObjectSlugs: string[];
  apiSlug: string | null;
};
const listsCache = new LRUCache<string, AttioListInfo[]>({
  max: 50,
});

/**
 * Per-list attribute cache. Populated lazily by `describeType` when
 * the editor first needs a list's fields. Repeated reads through the
 * 10-minute TTL avoid hammering `/v2/lists/{id}/attributes`.
 */
const listAttributesCache = new LRUCache<string, AttioAttribute[]>({
  max: 200,
});

/**
 * Per-attribute enum option cache. Attio serves select options and
 * status values from dedicated endpoints (`/options`, `/statuses`) —
 * never inline on the attributes list — so descriptor builds fetch them
 * per select/status attribute. Keyed by object/list id + attribute id;
 * both are workspace-unique UUIDs in real Attio so no team scoping is
 * needed.
 */
const attributeOptionsCache = new LRUCache<string, { id: string; name: string }[]>({
  max: 500,
});

/** Forget every workspace's cached catalogue (objects, lists, attributes,
 *  options): the next read asks Attio again. */
export function forgetAttioCatalogs(): void {
  objectCatalogCache.clear();
  listsCache.clear();
  listAttributesCache.clear();
  attributeOptionsCache.clear();
}

/**
 * Enrich select/status attributes with their option values so the
 * descriptor can surface `enumValues` — the extraction entity guide
 * (EXTRACT_VALUE) depends on them to show the LLM a field's allowed
 * values. A failed fetch degrades that attribute to an option-less
 * enum rather than failing the whole describe.
 */
async function withAttributeOptions(
  client: AttioApiClient,
  scope: { objectId?: string; listId?: string },
  attrs: AttioAttribute[],
  ttlMs: number,
): Promise<AttioAttribute[]> {
  return Promise.all(
    attrs.map(async (attr) => {
      if (attr.type !== 'select' && attr.type !== 'status') return attr;
      if (attr.options) return attr;
      const cacheKey = `${scope.objectId ?? scope.listId}:${attr.id}`;
      let options = attributeOptionsCache.get(cacheKey);
      if (!options) {
        try {
          options =
            attr.type === 'select'
              ? await client.listAttributeOptions({ ...scope, attributeId: attr.id })
              : await client.listStatuses({ ...scope, attributeId: attr.id });
          attributeOptionsCache.set(cacheKey, options, { ttl: ttlMs });
        } catch (err) {
          logger.warn('[AttioAdapter] failed to fetch attribute options', {
            attributeId: attr.id,
            attributeName: attr.name,
            type: attr.type,
            error: err instanceof Error ? err.message : String(err),
          });
          return attr;
        }
      }
      return { ...attr, options };
    }),
  );
}

/**
 * Synthetic outgoing references attached to every record type — Notes,
 * Tasks, Comments. Attio's real model lives the OTHER direction (Notes
 * carry parent_object + parent_record_id) but surfacing them as
 * outgoing-from-record refs gives the right TG-editor hierarchy
 * ("Companies has Notes") without polymorphic narrowing.
 *
 * `writable: true` is the edge-anchored create fact (the messaging
 * adapters' shape): `write record-[:Notes]->` creates the child AND its
 * attachment in one statement — which is the ONLY way these types are
 * created (a parentless create throws in the adapter), so the create
 * capability lives on this edge, never on a root collection (rule 0).
 */
const ATTACHABLE_TO_RECORDS: SchemaReferenceDescriptor[] = [
  { fieldId: 'Notes', targetTypeId: ATTIO_NOTE_TYPE_ID, cardinality: 'many', writable: true },
  { fieldId: 'Tasks', targetTypeId: ATTIO_TASK_TYPE_ID, cardinality: 'many', writable: true },
  { fieldId: 'Comments', targetTypeId: ATTIO_COMMENT_TYPE_ID, cardinality: 'many', writable: true },
];

/**
 * The LIST-ENTRY spelling of the attachables: an entry can READ its parent
 * record's notes/tasks and its own entry-scoped comments, but the adapter's
 * create path resolves parent links to an OBJECT record only — so from an
 * entry these edges are read-only for now. (POST /v2/comments does accept an
 * entry target; wiring the entry-parented create is recorded in plan 9, not
 * smuggled in here.)
 */
const ATTACHABLE_READS_FROM_ENTRIES: SchemaReferenceDescriptor[] = ATTACHABLE_TO_RECORDS.map(
  // Drop the write promise: absent IS the read-only fact now (layer 13).
  ({ writable: _writable, ...ref }) => ref,
);

/**
 * The up-hop from a list entry to the record it sits on. An entry's parent is
 * polymorphic over the workspace's objects, so — mirroring the webhook-event
 * per-object edges — we publish one edge per candidate object (named by the
 * object's display name), optionally scoped to the objects a specific list
 * attaches to. A traversal resolves only when the entry's `parent_object`
 * matches that edge's object; every other object edge yields `[]`
 * (`getRecordForListEntry`). `requiresLiveRecord`: the parent record must
 * still exist to hydrate, so it's excluded from the `delete` action variant.
 */
function recordBackEdges(
  objects: AttioObjectInfo[],
  scopeSlugs?: string[],
): SchemaReferenceDescriptor[] {
  const scoped =
    scopeSlugs && scopeSlugs.length > 0
      ? objects.filter((o) => o.slug != null && scopeSlugs.includes(o.slug))
      : objects;
  return scoped.map((obj) => ({
    fieldId: obj.name,
    targetTypeId: obj.name,
    cardinality: 'one' as const,
    requiresLiveRecord: true,
  }));
}

/**
 * Match a record-reference attribute against an edge name in ANY currency it
 * can arrive in:
 *   • the attribute's TITLE — the reference's `name`, hence the natural edge
 *     name AND (per `adapterNameResolver`) the write currency
 *     `parentLink.edgeName` / `linkRecords.edgeName` resolve to;
 *   • the api slug — the reference `fieldId` (the read currency), still what
 *     an unresolved/pass-through name carries;
 *   • the attribute UUID — the same fallback `fieldId` uses when a slug is
 *     absent.
 */
function matchesReferenceAttribute(attr: AttioAttribute, edge: string): boolean {
  return (
    attr.type === 'record-reference' &&
    (attr.name === edge || attr.apiSlug === edge || attr.id === edge)
  );
}

// ── Meta-type builders ──
// Each returns the static descriptor for a synthetic Attio meta type
// (Note, Task, Comment, generic List, generic List Entry, Webhook
// Event). Adapter dispatches to these from `describe(typeId)` so the
// editor gets a complete shape for any type the user navigates into,
// without the cost of bundling them into the eager descriptor.

/**
 * The list-membership write/read target. Unscoped (`scope` absent) it is the
 * generic `List` (ALL lists) — used only by the event edge now. Scoped to an
 * object it is that object's own membership type, its `listName` enum AND
 * discriminated variants FILTERED to the lists the object can join
 * (`parentObjectSlugs`), so the honesty is structural — the wrong lists aren't
 * in the type (layer 12).
 */
function describeListMeta(
  lists: AttioListInfo[],
  scope?: { typeId: string; displayName: string; objectSlug: string },
): SchemaTypeDescriptor {
  const joinable = scope
    ? lists.filter((l) => l.parentObjectSlugs.includes(scope.objectSlug))
    : lists;
  return {
    typeId: scope?.typeId ?? ATTIO_LIST_TYPE_ID,
    displayName: scope?.displayName ?? 'List',
    fields: [
      { fieldId: 'name', displayName: 'Name', kind: 'string', writable: false, required: false },
      { fieldId: 'id', displayName: 'ID', kind: 'string', writable: false, required: false },
      // The target-list selector for `write <record>-[:Lists]-> { listName: … }`.
      // REQUIRED (there is no default list) and WRITE-ONLY (you read a list by
      // its `Name`; `listName` only ever names the create's target). An `enum`
      // over the joinable list names, so a typo is a checker error, not a
      // runtime one — a create NAMES its target with a required enum, it does
      // not filter it with a WHERE.
      {
        fieldId: ATTIO_LIST_NAME_FIELD,
        displayName: ATTIO_LIST_NAME_FIELD,
        kind: 'enum',
        enumValues: joinable.map((l) => l.name),
        writable: true,
        readable: false,
        required: true,
        description: scope
          ? `Which list to add this ${scope.displayName.replace(/ List$/, '').toLowerCase()} record to — one of its lists.`
          : 'Which list to add the record to — one of the workspace\'s list names.',
      },
    ],
    references: [],
    // The list-membership write is a DISCRIMINATED UNION: `listName`'s literal
    // decides which per-list entry values are valid (VC Deal Flow carries
    // `Stage`, Pipeline carries none). Each list name maps to its own per-list
    // type, whose already-described write shape IS that variant. Enum options
    // (above) and these variant keys are BOTH `joinable` names — the same
    // catalog — so a literal can never enum-check-pass yet variant-select-fail.
    // The host projection composes the variants (no new fanout: the per-list
    // types are described in the same pass).
    discriminatedWrite: {
      discriminant: ATTIO_LIST_NAME_FIELD,
      variantTypes: Object.fromEntries(joinable.map((l) => [l.name, l.name])),
    },
  };
}

function describeListEntryMeta(): SchemaTypeDescriptor {
  return {
    typeId: ATTIO_LIST_ENTRY_TYPE_ID,
    displayName: 'List Entry',
    labelTemplate: 'List Entry — {listId}',
    fields: [
      { fieldId: 'parent_record_id', displayName: 'Parent Record ID', kind: 'string', writable: false, required: false },
      ...ATTIO_ENTRY_SYSTEM_DATE_FIELDS,
    ],
    // The GENERIC list entry is the union of all per-list types. Its members'
    // parent up-hops are distinctly named and differ per list, so their
    // INTERSECTION is empty (layer 11) — the generic publishes NO parent
    // up-hop. You reach the parent by narrowing to a list: the webhook event's
    // per-list entry edge lands the per-list type, which carries its one real
    // parent. Only the genuinely-universal attachable reads survive here (every
    // entry can carry notes/tasks/comments). Nothing targets this type anymore
    // (the per-list edges replaced the single `Entry` hop); it remains as the
    // by-name/sentinel describe.
    references: [...ATTACHABLE_READS_FROM_ENTRIES],
  };
}

// Task / Note / Comment write semantics: these create as CHILD ACTIONS of a
// record write (the parent link supplies the record they attach to — Attio's
// linked_records / parent_object / record target). Writable fields mirror
// exactly what POST /v2/tasks, /v2/notes and /v2/comments accept; everything
// else stays read-only. Kept in lockstep with `createTaskFromWrite` /
// `createNoteFromWrite` / `createCommentFromWrite` below — a field must not
// be published writable unless the matching create actually sends it.
function describeTaskMeta(): SchemaTypeDescriptor {
  return {
    typeId: ATTIO_TASK_TYPE_ID,
    displayName: 'Task',
    fields: [
      { fieldId: 'content_plaintext', displayName: 'Content', kind: 'string', writable: true, required: true },
      { fieldId: 'deadline_at', displayName: 'Deadline', kind: 'date', writable: true, required: false },
      { fieldId: 'is_completed', displayName: 'Completed', kind: 'boolean', writable: false, required: false },
      { fieldId: 'completed_at', displayName: 'Completed At', kind: 'date', writable: false, required: false },
      { fieldId: 'created_at', displayName: 'Created At', kind: 'date', writable: false, required: false },
    ],
    references: [],
  };
}

function describeNoteMeta(): SchemaTypeDescriptor {
  return {
    typeId: ATTIO_NOTE_TYPE_ID,
    displayName: 'Note',
    fields: [
      { fieldId: 'title', displayName: 'Title', kind: 'string', writable: true, required: true },
      { fieldId: 'content_plaintext', displayName: 'Content', kind: 'string', writable: true, required: true },
      { fieldId: 'parent_object', displayName: 'Parent Object', kind: 'string', writable: false, required: false },
      { fieldId: 'parent_record_id', displayName: 'Parent Record ID', kind: 'string', writable: false, required: false },
      { fieldId: 'created_at', displayName: 'Created At', kind: 'date', writable: false, required: false },
    ],
    references: [],
  };
}

function describeCommentMeta(): SchemaTypeDescriptor {
  return {
    typeId: ATTIO_COMMENT_TYPE_ID,
    displayName: 'Comment',
    fields: [
      { fieldId: 'content_plaintext', displayName: 'Content', kind: 'string', writable: true, required: true },
      // Attio requires every comment to carry a workspace-member author.
      // Authors set this by EMAIL (the same convention as actor-reference
      // fields on records); the write
      // resolves it to a workspace member and rejects unknown addresses.
      { fieldId: 'author', displayName: 'Author (email)', kind: 'string', writable: true, required: true },
      // Set Thread ID to reply into an existing thread; leave it blank to
      // start a new thread on the parent record the action is attached to.
      { fieldId: 'thread_id', displayName: 'Thread ID', kind: 'string', writable: true, required: false },
      { fieldId: 'resolved_at', displayName: 'Resolved At', kind: 'date', writable: false, required: false },
      { fieldId: 'created_at', displayName: 'Created At', kind: 'date', writable: false, required: false },
    ],
    references: [],
  };
}

/**
 * Synthetic `attio:file` type — one position per file-shaped value on a
 * record. The `File` field is the binary primitive (`kind: 'file'`): a
 * `FileRef` descriptor `resolveFileRef` redeems from Attio. The remaining
 * fields surface the file metadata Attio carries on the value (id, name,
 * content type, the display URL). Mirrors the slack:file shape so
 * `record-[:Files]->.\`File\`` resolves to a FileRef symmetrically across
 * adapters.
 */
function describeFileMeta(): SchemaTypeDescriptor {
  return {
    typeId: ATTIO_FILE_TYPE_ID,
    // No system name in a type/edge name (adapters/CLAUDE.md rule 5) — the
    // instance already says which system you're in.
    displayName: 'File',
    fields: [
      { fieldId: 'id', displayName: 'File Id', kind: 'string', writable: false, required: true },
      { fieldId: 'name', displayName: 'Name', kind: 'string', writable: false, required: false },
      { fieldId: 'contentType', displayName: 'Content Type', kind: 'string', writable: false, required: false },
      { fieldId: 'url', displayName: 'URL', kind: 'string', writable: false, required: false },
      // The binary primitive — a `FileRef` descriptor `resolveFileRef`
      // redeems via the Attio download endpoint. This is what
      // `record-[:Files]->.\`File\`` evaluates so file bytes reach
      // extraction / carry-forward. On the WRITE side it is the one input:
      // `write record-[:Files]-> { File: <file> }` uploads the bytes against
      // the parent record (`createFileFromWrite`, /v2/files/upload).
      { fieldId: 'data', displayName: 'File', kind: 'file', writable: true, required: true },
    ],
    references: [],
  };
}

export class AttioAdapter extends BaseAdapter {
  readonly adapterType = ATTIO_ADAPTER_TYPE;
  /** Objects and lists each carry their own attributes, fetched one call at a time.
   *  So a full-surface describe is refused and the author walks in instead. */
  readonly walksContainers = true;

  /**
   * A webhook pushes each record's changes (`Changes`, changes.ts).
   */
  readonly supportedTriggers = ATTIO_MANIFEST.supportedTriggers;

  /** Outgoing-only traversal, no edge properties, but resources yes (record
   *  attachments via `#resources`). */
  private apiClient: AttioApiClient | null = null;
  private readonly teamId: string;
  private readonly fetchCache = new Map<string, SourcePosition>();

  constructor(private readonly host: AttioHost) {
    super();
    this.teamId = host.tenant;
  }

  // ── 1. Schema introspection ────────────────────────────────────────────
  // The adapter publishes two primitives:
  //   • `listEntryPoints()` — lightweight catalog of types the editor's
  //     "Add action" picker offers in root mode + types author-time UI
  //     needs to enumerate. Costs one /v2/objects + one /v2/lists call,
  //     no per-type attribute fetches.
  //   • `describe(typeId)` — full descriptor for one type. Per-type
  //     attribute fetch happens here, lazily, only for the types the
  //     editor / engine actually lands on. Caller-cached at the
  //     trpc layer; adapter pays the API cost at most once per
  //     (team, typeId) per cache window.

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    const objects = await this.warmObjects();
    const lists = await this.listsIfReadable('listEntryPoints');

    const recordEntries: SchemaEntryPoint[] = objects.map((obj) => ({
      // The framework identity IS the pretty object name — the structured
      // slug/UUID lives only in the private cache. `externalId` keeps the raw
      // object UUID for callers that key on the external object.
      typeId: obj.name,
      displayName: obj.name,
      externalId: obj.id,
      writable: true,
      readable: true,
    }));
    const perListEntries: SchemaEntryPoint[] = (lists ?? []).map((list) => ({
      // Same: the list's display name is its framework identity; the list id
      // rides `externalId` (and the private cache).
      typeId: list.name,
      displayName: list.name,
      // The raw list UUID — lets generic consumers (e.g. the webhook-filter
      // editor) resolve `id.list_id` ↔ name without an Attio-specific catalog
      // fetch, mirroring how object entries carry `externalId: obj.id`.
      externalId: list.id,
      // READ-ONLY root: enumerating a list's entries is a real root read (a
      // list is enumerated in its own right — rule 8, `POST /v2/lists/{list}/
      // entries/query` needs no record). But a per-list ENTRY cannot be
      // created here: `createPerListEntry` requires the parent RECORD to
      // attach, which a root write can't supply (the honesty bug —
      // `writable: true` typechecked `write crm-[:`VC Deal Flow`]->` then
      // threw at run time for a missing parent). The entry WRITE lives on the
      // object edge instead: `write <record>-[:Lists]-> { list: "…", … }`,
      // where the record IS the parent (the write's subject) and the list is
      // named in the body. So the top-level list write now fails AT THE
      // CHECKER (no writable root ⇒ the meta collection edge carries no
      // `creatable`), never at run time.
      writable: false,
      readable: true,
    }));
    // One list-membership target per object — edge-creatable meta types (no
    // root promise, like the generic `List`): the create shape rides each
    // object's `Lists` edge, its enum filtered to that object's lists. Present
    // here so their names resolve (resolveTypeRef) and the resolver learns their
    // `listName` field for write-key translation.
    const membershipEntries: SchemaEntryPoint[] = objects.map((obj) => ({
      typeId: listMembershipTypeId(obj),
      displayName: listMembershipDisplayName(obj),
      writable: false,
      readable: false,
    }));
    // Each object's change type, which its records' `Changes` land on: named
    // so the resolver knows it, never listed (changes.ts).
    const changeEntries = objects.map(changeEntryPoint);
    if (lists === undefined) {
      const needsLists = new Set<string>([ATTIO_LIST_TYPE_ID]);
      return [...recordEntries, ...META_ENTRY_POINTS.filter((entry) => !needsLists.has(entry.typeId)), ...changeEntries];
    }
    return [...recordEntries, ...perListEntries, ...META_ENTRY_POINTS, ...membershipEntries, ...changeEntries];
  }

  /**
   * A delivery: Attio's batch of record events (`{ webhook_id, events }`),
   * each the arrival on its record's `Changes`, carrying the record as it is
   * now (changes.ts). It reads each record the batch names once, and each
   * object's attributes, as the connection's credential.
   */
  async preprocessInbound(input: { raw: unknown }): Promise<{ events: []; arrivals: ChangeArrival[] }> {
    const arrivals = await changeArrivals(input.raw, {
      object: (objectId) => this.objectNamedById(objectId),
      attributes: (object) => this.objectAttributes(object),
      record: async (object, recordId) => {
        try {
          const client = await this.getApiClient();
          const record = await client.getRecord({ objectId: object.slug ?? object.id, recordId });
          return { values: record.values, ...(record.created_at != null ? { createdAt: record.created_at } : {}) };
        } catch (err) {
          if (isHttp404(err)) return null;
          throw err;
        }
      },
    });
    return { events: [], arrivals };
  }

  /** A run waits on a record's `Changes` under its record id: the key each
   *  arrival on them names. */
  readonly arrivals: ArrivalsCapability = {
    awaitKeys: async ({ edge, heads }: { edge: string; heads: AwaitHead[] }): Promise<AwaitKey[]> => {
      if (edge !== ATTIO_CHANGES_EDGE) throw new Error(`attio: '${edge}' is not a listenable edge (only '${ATTIO_CHANGES_EDGE}')`);
      return heads.map((head) => ({ key: head.recordId }));
    },
  };

  /** The object a webhook event's `object_id` names (Attio's id; a slug is
   *  accepted too). An object made since the catalog was read is found by
   *  reading it again. */
  private async objectNamedById(objectId: string): Promise<AttioObjectInfo | undefined> {
    const named = (objects: AttioObjectInfo[]) => objects.find((o) => o.id === objectId || o.slug === objectId);
    const held = named((await this.warmObjects()));
    if (held !== undefined) return held;
    objectCatalogCache.delete(this.teamId);
    return named((await this.warmObjects()));
  }

  /** An object's attributes, as its record type and change type are built from. */
  private async objectAttributes(object: AttioObjectInfo): Promise<AttioAttribute[]> {
    const client = await this.getApiClient();
    return client.listAttributes({ objectId: object.id });
  }

  /**
   * Attio's walk. Its types are located by NAME — `describe` resolves an
   * object or list from the workspace catalogs — so the generic walk applies
   * despite the surface being large.
   *
   * EVERY root edge is STUBBED, and Attio is the reason stubbing exists.
   * Describing one target means fetching that object's or list's attributes;
   * the root has an edge per object and per list, so hydrating it fetches the
   * whole workspace to answer "what is in this connection". Measured at 10
   * upstream calls on a three-object dev workspace, and it scales with the
   * customer. The agent gets every name here for two calls, and pays one fetch
   * for the thing it actually touches.
   *
   * Deeper hops hydrate normally: a record's edges land on a handful of
   * related types, which is a frontier rather than a workspace.
   *
   */
  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    const atRoot =
      position.recordType === null ||
      position.recordType === META_RECORD_TYPE ||
      position.recordType === ADAPTER_META_TYPE_ID;

    // Standing on a NARROWED `Lists` member (`-[:Lists WHERE `Name` == "VC Deal
    // Flow"]->`). The member is addressed by the polymorphic edge's name, so
    // resolve it back to the concrete list and stand there — narrowing and
    // naming reach the SAME node, which is what makes them one edge presented
    // two ways rather than two claims.
    const narrowedList = await this.listNameForMember(position);
    const at = narrowedList !== undefined ? { ...position, recordType: narrowedList } : position;

    return this.withListMembers(
      await uniformWalk({
        adapterType: ATTIO_ADAPTER_TYPE,
        at,
        root: { ...(await this.describeMeta()), typeId: META_RECORD_TYPE },
        describe: (typeId) => this.describe(typeId),
      // Attio's object and list type ids ARE the natural names, so a stub
      // names its target correctly with no extra lookup — which is part of why
      // stubbing is cheap here.
      //
      // Hydrating the whole root was tried and measured at 2 upstream calls →
      // 10 (2026-07-19). Reverted: every root edge here is walkable, so a stub
      // costs one call for the edge you follow instead of ten for the ones you
      // don't.
      ...(atRoot
        ? {
            stubTarget: (reference) => stubTargetOf({ typeId: reference.targetTypeId }),
          }
        : {}),
      }),
    );
  }

  /**
   * The list a `-[:Lists WHERE …]->` member position names, if this position is
   * one. A member is addressed by the EDGE's name (`membersOf` matches on
   * `recordType`) and carries the list's id, which is what identifies it —
   * the label is for reading, the id is for resolving.
   */
  private async listNameForMember(position: SourcePosition): Promise<string | undefined> {
    if (position.recordType !== ATTIO_LISTS_EDGE) return undefined;
    const listId = positionRecordId(position);
    if (listId === undefined) return undefined;
    return (await this.warmLists()).find((l) => l.id === listId)?.name;
  }

  /**
   * Make `-[:Lists]->` NARROWABLE: one member per list this record can join.
   *
   * The members ride the hop as paths with no reference row of their own, which
   * is what a polymorphic edge IS — the same shape Airtable's bases and
   * Affinity's list collections use. Narrowing lands on the concrete list, the
   * same node the named `-[:`VC Deal Flow`]->` edge reaches: one relationship,
   * two spellings, never two different claims.
   *
   * READS are what narrowing serves here. A narrowed WRITE would not work —
   * a WHERE on a write edge is dropped before the adapter sees it — which is
   * why the write stays a discriminated union on the required `listName` enum
   * (describeListMembership), and why the per-list NAMED edges are the typed
   * write surface. The predicate is for finding, the enum is for naming.
   */
  private async withListMembers(hop: EdgesFromResult | null): Promise<EdgesFromResult | null> {
    if (!hop) return null;
    const listsRef = hop.descriptor.references.find((r) => r.fieldId === ATTIO_LISTS_EDGE);
    if (!listsRef) return hop;
    const objectSlug = await this.resolveObjectSlugFromRecordType(hop.descriptor.typeId);
    if (!objectSlug) return hop;
    const lists = await this.listsIfReadable('edgesFrom');
    if (lists === undefined) return hop;
    const joinable = lists.filter((l) => l.parentObjectSlugs.includes(objectSlug));
    if (joinable.length === 0) return hop;

    return {
      ...hop,
      targetPositions: {
        ...hop.targetPositions,
        // Keyed by list id — NOT by a reference `fieldId`, which is the
        // discriminator between a member and an edge's own address.
        ...Object.fromEntries(
          joinable.map((list) => [
            `list:${list.id}`,
            makeStablePosition({
              adapterType: ATTIO_ADAPTER_TYPE,
              recordType: ATTIO_LISTS_EDGE,
              recordId: list.id,
              data: { Name: list.name },
            }),
          ]),
        ),
      },
    };
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    // Accept the NATURAL type name (engine / checker currency) or the internal
    // typeId (resolver build, legacy callers) — `resolveTypeRef` normalizes
    // both. The synthetic/meta ids (`attio:list`, per-list ids, …)
    // are entry-point typeIds, so they pass through unchanged. Everything
    // below works on the internal `typeId`.
    const typeId = await this.resolveTypeRef(typeRef);
    // Adapter root — references list the entry-point types that snapshots
    // can fan out into. The TG's root traversal walks meta → a collection
    // edge to land on individual external records.
    if (typeId === ADAPTER_META_TYPE_ID) {
      return this.describeMeta();
    }
    // Synthetic meta types are FIXED internal sentinels (not user-renamable
    // external objects with a name↔id gap), so they're resolved by their
    // constant first — before the name cache. The remaining names (object
    // record types + per-list types) carry their pretty display name.
    if (typeId === ATTIO_LIST_TYPE_ID) {
      return describeListMeta(await this.warmLists());
    }
    // Per-object membership target — the `<Object> List` an object's `Lists`
    // edge lands on. Its enum + variants are filtered to that object's lists.
    if (typeId.startsWith(ATTIO_LIST_MEMBERSHIP_PREFIX)) {
      const slug = typeId.slice(ATTIO_LIST_MEMBERSHIP_PREFIX.length);
      const obj = (await this.warmObjects()).find((o) => (o.slug ?? o.id) === slug);
      if (!obj) return null;
      const lists = await this.warmLists();
      return describeListMeta(lists, {
        typeId,
        displayName: listMembershipDisplayName(obj),
        objectSlug: obj.slug ?? slug,
      });
    }
    if (typeId === ATTIO_LIST_ENTRY_TYPE_ID) {
      return describeListEntryMeta();
    }
    if (typeId === ATTIO_TASK_TYPE_ID) return describeTaskMeta();
    if (typeId === ATTIO_NOTE_TYPE_ID) return describeNoteMeta();
    if (typeId === ATTIO_COMMENT_TYPE_ID) return describeCommentMeta();
    if (typeId === ATTIO_FILE_TYPE_ID) return describeFileMeta();
    const changed = objectOfChangeType((await this.warmObjects()), typeId);
    if (changed) return describeChange(changed, await this.objectAttributes(changed));
    // Object record types: the name resolves to its structured identifier via
    // the private cache, then a lazy per-type attribute fetch builds the
    // descriptor. Per-list types fall through to their own builder. An unknown
    // name (drift) → null.
    const obj = await this.structuredIdFor(typeId);
    if (obj) return this.describeRecord(obj);
    const list = await this.structuredListFor(typeId);
    if (list) return this.describePerList(list);
    return null;
  }

  /** The workspace's objects, read once per cache window. Loaded apart from
   *  the lists: a key that cannot read the lists still reads and writes
   *  every object. */
  /** How long what is read from Attio is kept, in milliseconds (`schema_cache_seconds`). */
  private schemaTtlMs(): number {
    return (this.host.schemaCacheSeconds?.() ?? DEFAULT_SCHEMA_CACHE_SECONDS) * 1000;
  }

  private async warmObjects(): Promise<AttioObjectInfo[]> {
    const cached = objectCatalogCache.get(this.teamId);
    if (cached) return Array.from(cached.values());
    const client = await this.getApiClient();
    const objects = await client.listObjects();
    const map = new Map<string, AttioObjectInfo>();
    for (const obj of objects) map.set(obj.id, obj);
    objectCatalogCache.set(this.teamId, map, { ttl: this.schemaTtlMs() });
    return objects;
  }

  /** The workspace's lists, for what needs a list. A failure is never kept as
   *  "no lists": that would drop every list type until the cache expired, and
   *  a check would not say why. */
  private async warmLists(): Promise<AttioListInfo[]> {
    const cached = listsCache.get(this.teamId);
    if (cached) return cached;
    const client = await this.getApiClient();
    let lists: AttioListInfo[];
    try {
      lists = await client.listLists();
    } catch (err) {
      throw new Error(`AttioAdapter: reading the lists of the workspace failed, so the types of its lists cannot be told: ${err instanceof Error ? err.message : String(err)}`, { cause: err });
    }
    listsCache.set(this.teamId, lists, { ttl: this.schemaTtlMs() });
    return lists;
  }

  /** A name that may be a list's, read while the lists cannot be read, fails
   *  with Attio's reason rather than as a type the connection does not know. */
  private async failUnlessListsReadable(name: string): Promise<void> {
    await this.structuredListFor(name);
  }

  /** The lists for the catalog itself (the entry points, the root, a record's
   *  edges): when they cannot be read, the list types are left out with a
   *  warning and the objects are still served, since failing here would fail
   *  every read, write and check of the workspace. A program that names a list
   *  then reaches `warmLists` and fails by name with Attio's reason. */
  private async listsIfReadable(where: string): Promise<AttioListInfo[] | undefined> {
    try {
      return await this.warmLists();
    } catch (err) {
      logger.warn(`[AttioAdapter.${where}] the list types are left out: ${err instanceof Error ? err.message : String(err)}`);
      return undefined;
    }
  }

  // ── Name → structured-identifier cache ──────────────────────────────────
  // The framework names an Attio object or list only by its pretty
  // `displayName` (the object's name, the list's name) — that IS the
  // `recordType` every position carries and the `typeId` `listEntryPoints` /
  // `describe` publish. The Attio API, by contrast, routes on the object's
  // slug/UUID (or the list's id). These helpers are the PRIVATE map between
  // the two, derived from the SAME `warmObjects` / `warmLists` introspection that lists
  // entry points (cache-backed per team) — so every read/write/traverse
  // recovers its routing id from the recordType NAME here, on its first line,
  // never by parsing an `attio:<slug>` magic string. The slug-stringly
  // `parseObjectId` / `perListTypeId` codec is retired.

  /** Resolve an object type's pretty NAME to its structured identifier
   *  (`{ id, name, slug }` — the Attio API consumes `slug ?? id`). undefined
   *  when the name isn't a known object (the caller decides graceful-empty vs
   *  hard error). */
  private async structuredIdFor(name: string): Promise<AttioObjectInfo | undefined> {
    return (await this.warmObjects()).find((o) => o.name === name);
  }

  /** The write/read variant: a name that doesn't resolve is a hard error (the
   *  movement targets an object this connection can't see — drift). */
  private async requireStructuredId(name: string, method: string): Promise<AttioObjectInfo> {
    const obj = await this.structuredIdFor(name);
    if (!obj) {
      // Speak the NATURAL name even when handed an internal id (drift and
      // internal-currency paths) — internal ids never belong in a message a
      // user or agent reads (leakage audit, 2026-07-07).
      const natural = (await this.resolver()).naturalTypeName(name);
      throw new Error(`AttioAdapter.${method}: unrecognised recordType "${natural}".`);
    }
    return obj;
  }

  /** The Attio API object id for an object type NAME — slug preferred (stable
   *  across renames), UUID fallback. The single value `getRecord` /
   *  `createRecord` / `queryRecords*` / `deleteRecord` consume as `objectId`. */
  private async objectApiIdFor(name: string, method: string): Promise<string> {
    const obj = await this.requireStructuredId(name, method);
    return obj.slug ?? obj.id;
  }

  /** Resolve a per-list type's pretty NAME (the list's display name) to its
   *  list catalog entry. undefined when the name isn't a known list. */
  private async structuredListFor(name: string): Promise<AttioListInfo | undefined> {
    // A name the module knows without the lists (an object, a change type, a
    // fixed type) is never a list, so asking for it must not need them.
    const objects = await this.warmObjects();
    if (fixedTypeNames(objects).has(name)) return undefined;
    return (await this.warmLists()).find((l) => l.name === name);
  }

  /**
   * Adapter-root descriptor. Each entry point appears as an outgoing
   * reference whose `fieldId` matches the target typeId — the meta-edge
   * picker enumerates these as "Companies", "People", "<list>", and the
   * engine resolves them by typeId in `getRelated` /
   * `relatedPageFromMeta`, which serves object snapshots, per-list
   * entries, notes, tasks and lists.
   */
  private async describeMeta(): Promise<SchemaTypeDescriptor> {
    const objects = await this.warmObjects();
    const lists = (await this.listsIfReadable('describe')) ?? [];
    const objectReferences: SchemaReferenceDescriptor[] = objects.map((obj) => {
      // The collection edge + its target are both named by the object's
      // display name — the framework identity. A top-level object collection
      // is an unbounded fan-out — Attio narrows it natively via the
      // records-query API; the sort runs in the engine (chunk 4).
      return {
        fieldId: obj.name,
        targetTypeId: obj.name,
        cardinality: 'many',
        capability: ATTIO_NATIVE_EDGE_CAP,
        // The same create promise the object's entry point makes. Left off, the
        // walk called every object read-only — so describe and getStarted told
        // an author that `write crm-[:Companies]->` was not allowed, while the
        // checker (which reads the entry list) accepted it.
        writable: true,
      };
    });
    // The meta node's edges state the same promises the entry list makes —
    // the entry list and the walk must not disagree. Only OBJECTS and the
    // per-list collections carry a root edge. Note / Task / List / Comment /
    // File have NO meta edge at all: they are RECORD-OWNED (or list-owned) and
    // reachable only through their parent (rule 0 — the surface must not lie
    // about access; access lives where it is real). A record's changes are
    // listened to on its own `Changes` edge, never off the root.
    const perListReferences: SchemaReferenceDescriptor[] = lists.map((list) => ({
      fieldId: list.name,
      targetTypeId: list.name,
      cardinality: 'many' as const,
      // `listEntriesPageFromRoot` takes no filter and no sort argument — it
      // always pages the whole list — so a WHERE and an ORDER BY both run in
      // the engine over everything the list holds. `supportsLimit: true`
      // because that is still safe: the engine slices what it fetched, and
      // over-fetching is never wrong (D1) — the fetch was always going to be
      // the whole list either way.
      capability: ATTIO_BOUNDED_EDGE_CAP,
    }));
    return {
      typeId: ADAPTER_META_TYPE_ID,
      displayName: 'Attio',
      fields: [],
      references: [...objectReferences, ...perListReferences],
    };
  }

  /** Build a record type's full descriptor: object attributes →
   *  fields, record-references → references (target typeIds aligned
   *  with the slug-preferring convention), plus the synthetic
   *  per-list refs (lists scoped to this object) and Notes/Tasks/
   *  Comments attachable refs. */
  private async describeRecord(obj: AttioObjectInfo): Promise<SchemaTypeDescriptor | null> {
    const objects = await this.warmObjects();
    const lists = await this.listsIfReadable('describe');
    const objectsById = new Map<string, AttioObjectInfo>();
    for (const o of objects) objectsById.set(o.id, o);
    const client = await this.getApiClient();
    const base = await buildTypeDescriptor(client, obj, objectsById, this.schemaTtlMs());
    const matchingLists = obj.slug && lists !== undefined
      ? lists.filter((l) => l.parentObjectSlugs.includes(obj.slug!))
      : [];
    const perListRefs: SchemaReferenceDescriptor[] = matchingLists.map((list) => ({
      fieldId: list.name,
      targetTypeId: list.name,
      cardinality: 'many' as const,
      // A list's entries are filterable server-side; the sort runs in the engine.
      capability: ATTIO_NATIVE_EDGE_CAP,
      // WRITABLE — `write <record>-[:`VC Deal Flow`]-> { … }` adds this record
      // to that list. The write path has always supported it: `createRecord`
      // resolves a list by display name (`structuredListFor`) BEFORE the
      // generic branch and lands on the same `createPerListEntry`, which needs
      // exactly one parent link — which an edge write from a record supplies by
      // construction.
      //
      // It was read-only only because the flag was never set (absent in every
      // revision — no commit removed it). The documented read-only decision is
      // about the ROOT entry, where a write genuinely cannot supply a parent;
      // that reasoning never applied to a record-anchored edge.
      //
      // This edge also types its target CONCRETELY (`describePerList`), so
      // entry attributes check — where the generic `Lists` edge can only accept
      // `listName`, having no way to know which list's schema applies.
      writable: true,
    }));
    return {
      ...base,
      references: [
        ...base.references,
        ...perListRefs,
        ...ATTACHABLE_TO_RECORDS,
        changesEdge(obj),
        // Left out with the membership type it lands on when the lists cannot be read.
        ...(lists === undefined
          ? []
          : [
            {
              // Lists live under their PARENT OBJECT (rule 0): `record-[:Lists]->`
              // lands on the List nodes whose parent object is this record's —
              // filtered from the same /v2/lists catalog the instance already
              // holds, no extra call. READABLE ("which lists is this record in")
              // AND CREATABLE: `write <record>-[:Lists]-> { listName: "VC Deal
              // Flow" }` adds THIS record (the write's subject, hence the parent)
              // to the NAMED list, minting a list entry via `createListEntry`. The
              // list is NAMED in the body (`listName`, a required enum), not by a
              // WHERE — a WHERE on a write edge is silently dropped before the
              // adapter sees it (`singleWriteEdge` keeps only the edge name), and a
              // create names its target rather than filtering it. Creating the LIST
              // ITSELF is still schema administration the adapter doesn't offer (a
              // write here only ever attaches to an existing list). Rule 6: one
              // edge, read + create.
              fieldId: ATTIO_LISTS_EDGE,
              // This object's OWN membership type — so `write <record>-[:Lists]->`
              // offers only lists this object can join (layer 12), not every
              // workspace list.
              targetTypeId: listMembershipTypeId(obj),
              cardinality: 'many' as const,
              writable: true,
            },
          ]),
        {
          // Files (`record-[:Files]->`) — one `attio:file` position per
          // file-shaped value scanned out of the record's attribute envelope.
          // Each carries a `File` field returning a `FileRef` descriptor
          // `resolveFileRef` redeems from Attio. Symmetric with the
          // file-on-write path, and mirrors the slack `Files` edge.
          fieldId: ATTIO_FILES_REFERENCE,
          targetTypeId: ATTIO_FILE_TYPE_ID,
          cardinality: 'many' as const,
          name: ATTIO_FILES_REFERENCE_NAME,
          // Edge-anchored create: `write record-[:Files]-> { File: … }`
          // uploads against THIS record — the only way a file is created.
          writable: true,
        },
      ],
    };
  }

  /** Build a per-list type's full descriptor: the list's entry
   *  attributes become the type's fields. Caches per-list attribute
   *  fetches across calls. */
  private async describePerList(list: AttioListInfo): Promise<SchemaTypeDescriptor | null> {
    const cacheKey = `${this.teamId}:${list.id}`;
    let attrs = listAttributesCache.get(cacheKey);
    try {
      const client = await this.getApiClient();
      if (!attrs) {
        attrs = await client.listAttributes({ listId: list.id });
        listAttributesCache.set(cacheKey, attrs, { ttl: this.schemaTtlMs() });
      }
      // Enum options ride their own cache, so enriching after the
      // attribute-cache read stays cheap on repeat describes.
      attrs = await withAttributeOptions(client, { listId: list.id }, attrs, this.schemaTtlMs());
    } catch (err) {
      // With nothing kept from before, leaving the type out would make a
      // program's check say the list is unknown and never say why.
      if (!attrs) throw err;
    }
    const objects = await this.warmObjects();
    return buildPerListTypeDescriptor(list, attrs, objects);
  }

  // ── 2. Entity resolution ────────────────────────────────────────────────
  // Two stages, lowest-cost first:
  //   1. Match against existing linked_objects (Tier 0). The bridge says
  //      "we've already matched this Attio record up before" — adopt it.
  //   2. Query Attio's record API with a filter built from the action's
  //      uniqueness constraints + the values the engine intends to write.
  //      Catches the "KG knows about Acme, no bridge yet, but an Attio
  //      record with name=Acme already exists" case so we update it
  //      instead of creating a duplicate. Per-list synthetic types skip
  //      this — list-entry filtering needs a different endpoint and isn't
  //      wired today.

  async resolveEntity(input: ResolveEntityInput): Promise<ResolveEntityResult> {
    // The engine speaks NATURAL names: `recordType` is the type displayName,
    // `record` keys + constraint `field`s are field/edge displayNames. Resolve
    // them to this adapter's internal currency (the attribute slug the search
    // + bridge `external_object_type` are keyed by) on the first line; a name
    // admissible as either a property or an edge resolves property-first
    // (`tryFieldId`) then edge (`tryEdgeReadId`), else passes through. The edge
    // arm resolves to the reference's `fieldId` — the ATTRIBUTE SLUG — because
    // everything downstream (`attrBySlug`, `buildAttioPredicate`, the record
    // filter) is keyed by slug; the edge's natural NAME is its title, which is
    // not a currency Attio's API understands.
    const resolver = await this.resolver({ types: [input.recordType] });
    const recordType = await this.resolveTypeRef(input.recordType);
    const naturalType = naturalName(input.recordType);
    const toInternalField = (field: string): string =>
      resolver.tryFieldId(naturalType, naturalName(field)) ??
      resolver.tryEdgeReadId(naturalType, naturalName(field)) ??
      field;

    const record: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(input.record)) {
      record[toInternalField(key)] = value;
    }
    const constraints: UniquenessConstraints = {
      any: input.constraints.any.map((branch) => ({
        all: branch.all.map((entry) => ({ ...entry, field: toInternalField(entry.field) })),
      })),
    };
    const internalInput: ResolveEntityInput = { ...input, recordType, record, constraints };

    const bridgeMatch = this.resolveByBridge(internalInput);
    if (bridgeMatch) return bridgeMatch;
    const result = await this.resolveByConstraints(internalInput);
    // Candidate `data` is keyed by Attio attribute slug (internal). The engine
    // arbitrates exactness against the NATURAL-keyed asserted record, so rename
    // each candidate's data keys back to their display names.
    return { candidates: await this.toNaturalCandidates(result.candidates, recordType) };
  }

  /** Rename each candidate `ExternalRecordRef.data` key from the Attio
   *  attribute slug (internal) to its field displayName (natural), so the
   *  engine's arbitration sees the same currency as the asserted record.
   *  Built from this type's own descriptor; an unmapped slug passes through. */
  private async toNaturalCandidates(
    candidates: ResolveEntityResult['candidates'],
    internalRecordType: string,
  ): Promise<ResolveEntityResult['candidates']> {
    if (candidates.length === 0) return candidates;
    const descriptor = await this.describe(internalRecordType);
    const naturalBySlug = new Map<string, string>();
    for (const f of descriptor?.fields ?? []) naturalBySlug.set(f.fieldId, f.displayName);
    return candidates.map((c) => {
      const data: Record<string, unknown> = {};
      for (const [slug, value] of Object.entries(c.data)) {
        data[naturalBySlug.get(slug) ?? slug] = value;
      }
      return { ...c, data };
    });
  }

  private resolveByBridge(input: ResolveEntityInput): ResolveEntityResult | null {
    if (input.candidates.length === 0) return null;
    const matching = input.candidates
      .filter((c: LinkedObjectCandidate) => c.external_object_type === input.recordType)
      .sort(
        (a, b) =>
          new Date(b.created_at ?? 0).getTime() -
          new Date(a.created_at ?? 0).getTime(),
      );
    if (matching.length === 0) return null;
    // A single bridge hit is the unambiguous match — the external id is the
    // linked_object's recorded Attio record id.
    return {
      candidates: [
        {
          adapterType: ATTIO_ADAPTER_TYPE,
          externalId: matching[0].external_id,
          data: {},
        },
      ],
    };
  }

  private async resolveByConstraints(
    input: ResolveEntityInput,
  ): Promise<ResolveEntityResult> {
    if (input.constraints.any.length === 0) return { candidates: [] };
    // `recordType` is the object's NATURAL name; recover its structured id
    // from the private cache. A per-list type name (or any non-object name)
    // resolves to no object — per-list entry resolution (`/v2/lists/<id>/
    // entries/query`) has a different filter shape and slippery
    // single-entry-per-list semantics, so it's skipped until there's a real
    // need to wire it.
    const obj = await this.structuredIdFor(input.recordType);
    if (!obj) {
      // Answering "no match" would create an entry whatever the list holds.
      if ((await this.structuredListFor(input.recordType)) !== undefined) {
        throw new WriteNotAppliedError(
          `AttioAdapter: unique by on the list ${input.recordType} is not supported yet: the module cannot search a list's entries for one that already fits, so the write cannot tell whether it would create a second one. Nothing was written. Write the entry without unique by.`,
        );
      }
      return { candidates: [] };
    }

    // Attribute metadata is needed to translate each constraint property
    // into the right Attio filter shape — typed attributes (domain,
    // email-address, phone-number, reference) require a sub-attribute
    // wrapper, and multi-value attributes must not be filtered with an
    // array value (Attio rejects with `filter_error`). Cache hit is the
    // common case here; first-time miss falls back to a live fetch.
    // Without them the filter takes the wrong shape and finds nothing, and the
    // write would then create a record that is already there.
    let attrs: AttioAttribute[];
    try {
      const client = await this.getApiClient();
      attrs = await client.listAttributes({ objectId: obj.id });
    } catch (err) {
      throw matchSearchFailed({ recordType: input.recordType, why: `could not be built: reading the attributes of ${input.recordType} failed`, cause: err });
    }
    const attrBySlug = new Map<string, AttioAttribute>();
    for (const a of attrs) {
      if (a.apiSlug) attrBySlug.set(a.apiSlug, a);
      attrBySlug.set(a.id, a);
    }

    // Each constraint branch becomes a conjunction of scalar entries —
    // `field` names the Attio attribute slug, value comes from the asserted
    // record. When a value is an array (multi-value source), cartesian-expand
    // so each emitted branch is a pure scalar AND — Attio's filter language
    // has no "array equality" form. The engine arbitrates exactness
    // separately (3b §3.2), so the adapter only builds the search.
    type ScalarEntry = { propTypeId: string; value: unknown; fuzzy: boolean };
    const branches: { entries: ScalarEntry[] }[] = [];
    for (const branch of input.constraints.any) {
      let usable = true;
      let expanded: ScalarEntry[][] = [[]];
      for (const entry of branch.all) {
        const raw = input.record[entry.field];
        if (raw === null || raw === undefined || raw === '') {
          usable = false;
          break;
        }
        // Edge-valued uniqueness: the engine folds a resolved neighbour in as
        // `{ id }` (compound identity via a reference attribute). For a
        // reference attribute, unwrap to the neighbour's record id —
        // `buildAttioPredicate` then emits Attio's reference filter
        // (`target_record_id`). Any other attribute holding an object is
        // unfilterable; skip the branch rather than coerce it into a broken
        // scalar filter.
        let unwrapped: unknown = raw;
        if (
          typeof raw === 'object' &&
          !Array.isArray(raw) &&
          raw !== null &&
          'id' in (raw as Record<string, unknown>)
        ) {
          const attrType = attrBySlug.get(entry.field)?.type;
          if (attrType !== 'record-reference' && attrType !== 'actor-reference') {
            usable = false;
            break;
          }
          unwrapped = (raw as { id: unknown }).id;
        }
        const values = Array.isArray(unwrapped)
          ? unwrapped.filter((v) => v !== null && v !== undefined && v !== '')
          : [unwrapped];
        if (values.length === 0) {
          usable = false;
          break;
        }
        const next: ScalarEntry[][] = [];
        for (const partial of expanded) {
          for (const v of values) {
            next.push([...partial, { propTypeId: entry.field, value: v, fuzzy: !!entry.fuzzy }]);
          }
        }
        expanded = next;
      }
      if (!usable) continue;
      for (const entries of expanded) {
        if (entries.length > 0) branches.push({ entries });
      }
    }
    if (branches.length === 0) return { candidates: [] };

    const filterBranches = branches.map((b) => buildAttioBranchFilter(b.entries, attrBySlug, []));
    const filter =
      filterBranches.length === 1
        ? filterBranches[0]
        : { $or: filterBranches };

    const judgeCandidates = this.host.judgeCandidates?.() ?? DEFAULT_JUDGE_CANDIDATES;
    // One more than the judge takes, so a list that was cut is told from one
    // that was not; in pages no larger than the snapshot's, so what Attio
    // does with a larger limit never decides it. A short page is the end.
    const matches: AttioRecord[] = [];
    try {
      const client = await this.getApiClient();
      for (;;) {
        const limit = Math.min(SNAPSHOT_PAGE_SIZE, judgeCandidates + 1 - matches.length);
        const page = await client.queryRecordsWithFilter({ objectId: obj.id, filter, limit, offset: matches.length });
        matches.push(...page);
        if (page.length < limit || matches.length > judgeCandidates) break;
      }
    } catch (err) {
      // "No match" here would create a second record.
      throw matchSearchFailed({ recordType: input.recordType, why: 'failed, so the write cannot tell whether it would create a second one', cause: err });
    }

    if (matches.length === 0) return { candidates: [] };
    // A cut list would let the write create a record that is already there.
    if (matches.length > judgeCandidates) {
      throw new WriteNotAppliedError(
        `AttioAdapter: more than ${judgeCandidates} ${input.recordType} records in Attio fit the written unique by fields, and the judge takes at most ${judgeCandidates} candidates (the setting judge_candidates), so the write cannot offer them all. Nothing was written. ` +
          `Name a narrower unique by, or raise the setting: listen-fire connect @lf/attio --setting judge_candidates=${judgeCandidates * 2}.`,
      );
    }

    // Flatten each returned record's attribute values into the flat
    // currency's `data` bag. No linked_object bridge yet — this is the
    // pre-bridge path; the engine reads `externalId` for the update and
    // writes a bridge after the write completes. Per-candidate exactness
    // is no longer attributed here: the engine arbitrates over the held
    // constraints in T2 (the flat currency carries no exactness flag).
    const candidates = matches.map((rec) => {
      const data: Record<string, unknown> = {};
      for (const [attrKey, raw] of Object.entries(rec.values ?? {})) {
        const v = extractAttioValue(raw);
        if (v !== null && v !== undefined && v !== '') data[attrKey] = v;
      }
      return {
        adapterType: ATTIO_ADAPTER_TYPE,
        externalId: rec.id.record_id,
        data,
      };
    });

    return { candidates };
  }

  // ── 3. Field-level access ───────────────────────────────────────────────

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    // A change (an arrival's landing) holds its fields flat, by their names.
    const changed = objectOfChangeType((await this.warmObjects()), input.position.recordType);
    if (changed) return changeFieldOf(positionData(input.position), input.fieldId);
    if (!isStablePosition(input.position)) {
      if (input.position.adapterType !== this.adapterType) {
        throw new Error(
          `AttioAdapter.getFieldValue expects ${this.adapterType} positions; got ${input.position.adapterType}`,
        );
      }
      // `attio:file` positions (reached via `record-[:Files]->`) carry a
      // parsed file record on `data`. The program names the field by its
      // NATURAL displayName (`File`, `Name`, `Content Type`); resolve it to
      // the internal field id the parsed record is keyed by, then read it.
      // The `File` (`data`) field is the binary primitive — a `FileRef`
      // descriptor `resolveFileRef` redeems via the Attio download endpoint.
      const fileRecordType = input.position.recordType;
      // Naming the type is entries-only and free; describing it is not, so the
      // scoped resolve happens INSIDE the branch that actually reads a field.
      const naturalFileType = (await this.resolver()).naturalTypeName(ATTIO_FILE_TYPE_ID);
      if (fileRecordType === ATTIO_FILE_TYPE_ID || fileRecordType === naturalFileType) {
        const data = positionData(input.position) as AttioFileRecord | null | undefined;
        const fileFieldId = (await this.resolver({ types: [ATTIO_FILE_TYPE_ID] })).fieldId(
          naturalName(naturalFileType),
          naturalName(input.fieldId),
        );
        if (fileFieldId === 'data') return this.attioFileRef(data ?? null);
        return data ? (data[fileFieldId as keyof AttioFileRecord] ?? null) : null;
      }
      throw new Error(`AttioAdapter.getFieldValue: no field "${input.fieldId}" on a ${input.position.recordType ?? 'position'} that is not a record`);
    }

    if (input.position.adapterType !== this.adapterType) {
      throw new Error(
        `AttioAdapter.getFieldValue expects ${this.adapterType} positions; got ${input.position.adapterType}`,
      );
    }

    // The program names the field by its NATURAL displayName; resolve it to
    // this adapter's internal currency — the attribute slug `record.values`
    // (and the synthetic types' flat data) are keyed by — and the position's
    // NATURAL recordType to its internal typeId, on the first line.
    const typeId = input.position.recordType !== null
      ? await this.resolveTypeRef(input.position.recordType)
      : null;
    const fieldId = await this.resolveFieldId(input.position, input.fieldId);

    // Synthetic non-record types (list, list_entry, task, note, comment)
    // store materialized GET-response fields flat — no Attio
    // typed-array unwrapping. The recordType check is the seam between
    // "this came from /v2/objects/<obj>/records/<id>" and "this came
    // from a per-entity endpoint with a normal flat shape."
    const SYNTHETIC_FLAT_TYPES = new Set<string>([
      ATTIO_LIST_TYPE_ID,
      ATTIO_LIST_ENTRY_TYPE_ID,
      ATTIO_TASK_TYPE_ID,
      ATTIO_NOTE_TYPE_ID,
      ATTIO_COMMENT_TYPE_ID,
    ]);
    if (
      typeId !== null &&
      (SYNTHETIC_FLAT_TYPES.has(typeId) || typeId.startsWith(ATTIO_LIST_MEMBERSHIP_PREFIX))
    ) {
      const data = positionData(input.position) as Record<string, unknown> | null | undefined;
      return data?.[fieldId] ?? null;
    }

    const data = positionData(input.position) as Record<string, unknown> | null | undefined;
    if (!data) return null;

    // Attio record positions store values as `{ [slug]: [{ value | full_name | ... }] }`.
    const raw = data[fieldId];
    return extractAttioValue(raw);
  }

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.direction !== 'outgoing') {
      throw new Error(
        `AttioAdapter.getRelated only supports outgoing direction (incoming traversal isn't supported by Attio's API).`,
      );
    }

    // Adapter-root → collection. The edge fieldId is the record entry
    // type (e.g. `attio:companies`); we walk the snapshot iterator and
    // materialize one external-record position per yielded event. Builds
    // on the existing `snapshot()` primitive — collection iteration is
    // not a separate API. The streaming variant (`iterateRelated`) is
    // preferred by the engine; this eager collector is kept for callers
    // (and adapters) that don't have the streaming path wired.
    if (input.position.recordType === META_RECORD_TYPE) {
      // Meta-root hop: the NATURAL edge name is the target type's display
      // name (`Companies`, `People`, …). Resolve it to the internal typeId
      // `getRelatedFromMeta` scans (`attio:companies`).
      await this.failUnlessListsReadable(naturalName(input.fieldId));
      const recordType = (await this.resolver()).collectionTypeId(naturalName(input.fieldId));
      // Push the hop's WHERE down to the records-query API so an unbounded
      // collection never pages every record (chunk 7). Falls back to a
      // pre-built nativeFilter if the engine supplied one.
      let nativeFilter = input.nativeFilter;
      if (nativeFilter === undefined && input.where !== undefined) {
        nativeFilter = (
          await this.translateFilter({ expression: input.where, entityType: recordType })
        ).native;
      }
      return this.getRelatedFromMeta({ edgeFieldId: recordType, nativeFilter });
    }

    // A change → the record it changed, read from Attio now.
    const changed = objectOfChangeType((await this.warmObjects()), input.position.recordType);
    if (changed) {
      if (naturalName(input.fieldId) !== changed.singular) return [];
      return this.changedRecord(changed, positionData(input.position));
    }

    if (!isStablePosition(input.position)) {
      throw new Error(
        `AttioAdapter.getRelated expects external-record positions for fieldId="${input.fieldId}"; got ${input.position.recordType ?? 'unknown'}`,
      );
    }

    // `__list_membership` is a synthetic adapter sentinel — it isn't in the
    // record's published references, so resolving it would (correctly) drift.
    // Cross it verbatim, like `#resources`.
    if (input.fieldId === ATTIO_LIST_MEMBERSHIP_FIELD) {
      return this.getListMemberships({
        record: input.position,
      });
    }

    // List entry → parent record back-edge. From a list-entry position (the
    // generic `attio:list_entry` meta type, or a per-list type) an object-named
    // edge hops up to the record the entry sits on. Matched by object display
    // name BEFORE the generic edge resolver — like the webhook-event record
    // edge — because the entry type isn't keyed for object edges in the edge
    // resolver. Resolution is gated on the entry's `parent_object` matching
    // that object; a non-object edge on a list entry falls through below.
    if (await this.isListEntryRecordType(input.position.recordType)) {
      const targetObject = await this.findObjectByDisplayName(naturalName(input.fieldId));
      if (targetObject) {
        return this.getRecordForListEntry({ position: input.position, targetObject });
      }
    }

    // Resolve the NATURAL edge name to this adapter's read currency against
    // the position's NATURAL record type. For Attio record edges the read
    // currency IS the published reference fieldId (per-list refs publish the
    // list's display name; record-references publish the attribute slug), so
    // the resolved id is exactly what the branches below match on — and an
    // edge the schema doesn't publish drifts loudly instead of silently.
    const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);

    // Files (`record-[:Files]->`): the record's file-shaped attribute values
    // UNION the files attached via Attio's files API (GET /v2/files, whose
    // object + record_id params are REQUIRED — the record scope IS the read).
    if (edgeId === ATTIO_FILES_REFERENCE) {
      return this.getFilesForRecord(input.position);
    }

    // Downstream per-list / reference helpers key on the INTERNAL record
    // type (`attio:<slug>`); resolve the position's NATURAL type once.
    const internalRecordType = input.position.recordType !== null
      ? await this.resolveTypeRef(input.position.recordType)
      : input.position.recordType;

    // Per-list edge: a record's `-[:<List Name>]->` traversal. The resolved
    // edge id is the list's display name; we resolve it to a list whose
    // parent_object matches this record's object type, then fetch the
    // entries for this record.
    const perListEdge = await this.findPerListEdgeByName({
      recordType: internalRecordType,
      edgeName: edgeId,
    });
    if (perListEdge) {
      return this.getListEntriesForRecord({
        record: input.position,
        list: perListEdge,
      });
    }

    // Attachables (`record-[:Notes|Tasks|Comments]->`) — the record-scoped
    // reads behind the ATTACHABLE_TO_RECORDS references. Each is a real API
    // scope, verified against the OpenAPI spec: notes filter by
    // parent_object + parent_record_id, tasks by linked_object +
    // linked_record_id, and comments ride threads (GET /v2/threads scoped by
    // record — or by entry, for a list-entry position). These edges were
    // published readable with no read behind them (d255f1016's loose end).
    if (edgeId === 'Notes' || edgeId === 'Tasks' || edgeId === 'Comments') {
      return this.getAttachablesForPosition({
        position: input.position,
        edgeId,
        internalRecordType,
      });
    }

    // `record-[:Lists]->` — the lists under this record's object (rule 0).
    if (edgeId === 'Lists') {
      return this.getListsForRecord(input.position);
    }

    // Record-reference attributes (record → record): the record's own value
    // names its targets — read it and fetch each. (7_readable_means_readable.md
    // category 3: this edge was published readable with no read behind it.)
    const referenceResults = await this.getRecordReferenceTargets({
      position: input.position,
      edgeId,
    });
    if (referenceResults !== undefined) return referenceResults;

    throw new Error(
      `AttioAdapter.getRelated for fieldId="${input.fieldId}" is not yet implemented. Per-list edges, Notes/Tasks/Comments/files/Lists, record-reference attributes and __list_membership are supported.`,
    );
  }

  /**
   * The record-scoped attachable reads. Scope derivation:
   *
   * - an OBJECT RECORD position scopes by its own object slug + record id;
   * - a LIST-ENTRY position scopes Notes/Tasks by its PARENT record (notes
   *   and tasks attach to records, never to entries — the entry's own
   *   `parent_object`/`parent_record_id` name it), and Comments by the ENTRY
   *   itself (threads are natively entry-scopable:
   *   GET /v2/threads?entry_id&list).
   *
   * A parent the position can't confirm is an empty traversal (the same
   * semantics as the list-entry record back-edge); an unknown OBJECT type is
   * drift and throws.
   */
  private async getAttachablesForPosition(input: {
    position: SourcePosition;
    edgeId: 'Notes' | 'Tasks' | 'Comments';
    internalRecordType: string | null;
  }): Promise<RelatedResult[]> {
    const isEntry = await this.isListEntryRecordType(input.internalRecordType);
    const data = positionData(input.position) as Record<string, unknown> | null | undefined;

    if (isEntry && input.edgeId === 'Comments') {
      const entryId = positionRecordId(input.position);
      const rawListId = data?.list_id;
      // A per-list position knows its list by NAME (its recordType); a
      // generic entry carries `list_id` in its data (stamped at minting).
      const listId =
        typeof rawListId === 'string' && rawListId.length > 0
          ? rawListId
          : (await this.structuredListFor(naturalName(input.position.recordType ?? '')))?.id;
      if (typeof entryId !== 'string' || entryId.length === 0 || listId === undefined) {
        logger.warn('[AttioAdapter.getRelated] list entry without a resolvable list — empty Comments traversal', {
          recordType: input.position.recordType,
        });
        return [];
      }
      return this.collectThreadComments({ entryId, list: listId });
    }

    // Notes/Tasks scope: the record itself, or the entry's parent record.
    const scope = isEntry
      ? (() => {
          const parentObject = data?.parent_object;
          const parentRecordId = data?.parent_record_id;
          return typeof parentObject === 'string' && typeof parentRecordId === 'string'
            ? { objectSlug: parentObject, recordId: parentRecordId }
            : null;
        })()
      : await (async () => {
          const naturalType = naturalName(input.position.recordType ?? '');
          const objectSlug = await this.objectApiIdFor(naturalType, 'getRelated');
          const recordId = positionRecordId(input.position);
          return typeof recordId === 'string' && recordId.length > 0
            ? { objectSlug, recordId }
            : null;
        })();
    if (scope === null) return [];

    const client = await this.getApiClient();
    if (input.edgeId === 'Notes') {
      const results: RelatedResult[] = [];
      let offset = 0;
      while (true) {
        const page = await client.listNotesPage({
          limit: NOTES_PAGE_SIZE,
          offset,
          parentObject: scope.objectSlug,
          parentRecordId: scope.recordId,
        });
        for (const note of page) results.push({ position: await this.notePosition(note) });
        if (page.length < NOTES_PAGE_SIZE) return results;
        offset += page.length;
      }
    }
    if (input.edgeId === 'Tasks') {
      const results: RelatedResult[] = [];
      let offset = 0;
      while (true) {
        const page = await client.listTasksPage({
          limit: SNAPSHOT_PAGE_SIZE,
          offset,
          linkedObject: scope.objectSlug,
          linkedRecordId: scope.recordId,
        });
        for (const task of page) results.push({ position: await this.taskPosition(task) });
        if (page.length < SNAPSHOT_PAGE_SIZE) return results;
        offset += page.length;
      }
    }
    return this.collectThreadComments({ recordId: scope.recordId, object: scope.objectSlug });
  }

  /** Page the threads for one record or entry and flatten their inline
   *  comments into positions — Attio has no list-comments endpoint; the
   *  thread hop is the ONLY way to enumerate them (threads carry their
   *  comments inline, sorted by created_at). */
  private async collectThreadComments(scope: {
    recordId?: string;
    object?: string;
    entryId?: string;
    list?: string;
  }): Promise<RelatedResult[]> {
    const client = await this.getApiClient();
    const results: RelatedResult[] = [];
    let offset = 0;
    while (true) {
      const page = await client.listThreadsPage({
        limit: THREADS_PAGE_SIZE,
        offset,
        ...scope,
      });
      for (const thread of page) {
        for (const comment of thread.comments) {
          results.push({ position: await this.commentPosition(comment) });
        }
      }
      if (page.length < THREADS_PAGE_SIZE) return results;
      offset += page.length;
    }
  }

  /**
   * `record-[:Files]->` — BOTH file surfaces of a record, deduped by file id:
   *
   * - file-shaped ATTRIBUTE values scanned out of the record's own envelope
   *   (`parseAttioFileEntry` — detection by value shape, since Attio's
   *   attribute catalogue doesn't enumerate a file kind);
   * - the record's attached files via GET /v2/files (object + record_id are
   *   REQUIRED there — which is exactly why the `Attio File` root is
   *   write-only: a file exists only on its record). This is where files
   *   uploaded through `write record-[:Files]->` (POST /v2/files/upload)
   *   live, so without this half the write path's own output was unreadable.
   *
   * Each position's `File` field returns the byte-bearing FileRef. An API
   * listing failure degrades to the envelope files with a warning (partial
   * data over a dead read — same trade as the other traversal fetches).
   */
  private async getFilesForRecord(position: SourcePosition): Promise<RelatedResult[]> {
    const recordType = (await this.resolver()).naturalTypeName(ATTIO_FILE_TYPE_ID);
    const files: AttioFileRecord[] = [...this.resolveFileRefs(position)];
    const seen = new Set(files.map((f) => f.id));

    const recordId = positionRecordId(position);
    const naturalType = naturalName(position.recordType ?? '');
    const objectSlug = (await this.structuredIdFor(naturalType))?.slug;
    if (typeof recordId === 'string' && recordId.length > 0 && objectSlug) {
      try {
        const client = await this.getApiClient();
        let cursor: string | undefined;
        do {
          const page = await client.listFilesPage({
            object: objectSlug,
            recordId,
            cursor,
          });
          for (const file of page.files) {
            if (seen.has(file.id.file_id)) continue;
            seen.add(file.id.file_id);
            files.push({
              id: file.id.file_id,
              name: file.name ?? null,
              contentType: file.content_type ?? null,
              url: null,
            });
          }
          cursor = page.nextCursor ?? undefined;
        } while (cursor !== undefined);
      } catch (err) {
        // Only the files on the record's attributes would be part as the whole.
        if (!isHttp404(err)) {
          throw new Error(`AttioAdapter: reading the files of the record ${recordId} failed, so its files cannot be told: ${err instanceof Error ? err.message : String(err)}`, { cause: err });
        }
        logger.warn('[AttioAdapter.getRelated] the record is gone from /v2/files; serving attribute-envelope files only', { recordId });
      }
    }

    return files.map((file) => ({
      position: makeUnstablePosition({
        adapterType: this.adapterType,
        recordType,
        data: file,
      }),
    }));
  }

  /**
   * Traverse a record-reference attribute (`company-[:Team]->`). The resolved
   * `edgeId` is the reference attribute's slug; the record's OWN value under
   * that slug names the targets (`[{ target_object, target_record_id }]`), so
   * the only fetches are the target records themselves. Returns `undefined`
   * when the edge isn't a record-reference attribute of this record's object
   * (caller falls through to the unknown-edge error); an empty or absent
   * value is an empty traversal; a dead target is skipped with a warning.
   */
  private async getRecordReferenceTargets(input: {
    position: SourcePosition;
    edgeId: string;
  }): Promise<RelatedResult[] | undefined> {
    const naturalType = naturalName(input.position.recordType ?? '');
    const { attrBySlug } = await this.attrTypesForObject(naturalType);
    if (attrBySlug.get(input.edgeId)?.type !== 'record-reference') return undefined;

    const data = positionData(input.position) as Record<string, unknown> | null | undefined;
    const rawValue = data?.[input.edgeId];
    if (rawValue == null) return [];
    const valueEntries = Array.isArray(rawValue) ? rawValue : [rawValue];

    const objects = await this.warmObjects();
    const client = await this.getApiClient();
    const results: RelatedResult[] = [];
    for (const entry of valueEntries) {
      if (entry === null || typeof entry !== 'object') continue;
      const ref = entry as Record<string, unknown>;
      // Attio stamps a value that no longer holds with `active_until`, and
      // lets a value be scheduled to end: it holds until that time. The
      // records endpoints answer only active values, so this guards a value
      // read some other way. Every active entry is answered, never "the first":
      // two on a single valued attribute must fail the run, not be hidden.
      if (!activeNow(ref)) continue;
      const targetRecordId = ref.target_record_id;
      const targetObjectKey = ref.target_object;
      if (typeof targetRecordId !== 'string' || targetRecordId.length === 0) continue;
      // The value names the target object by slug (or UUID); the emitted
      // position must carry the object's NATURAL name — the framework
      // identity, exactly as `getRecordForEvent` stamps it.
      const targetObj = objects.find(
        (o) => o.slug === targetObjectKey || o.id === targetObjectKey,
      );
      if (!targetObj) {
        logger.warn('[AttioAdapter.getRelated] record-reference target object not in catalog', {
          edgeId: input.edgeId,
          targetObject: targetObjectKey,
        });
        continue;
      }
      const cacheKey = `${this.adapterType}:${targetObj.name}:${targetRecordId}`;
      const cached = this.fetchCache.get(cacheKey);
      if (cached) {
        results.push({ position: cached });
        continue;
      }
      try {
        const record = await client.getRecord({
          objectId: targetObj.slug ?? targetObj.id,
          recordId: targetRecordId,
        });
        const position: SourcePosition = makeStablePosition({
          adapterType: this.adapterType,
          recordType: targetObj.name,
          recordId: record.id.record_id,
          data: record.values,
        });
        this.fetchCache.set(cacheKey, position);
        results.push({ position });
      } catch (err) {
        // A target deleted since the reference was written is in no workspace to read.
        if (!isHttp404(err)) {
          throw new Error(`AttioAdapter: reading the record ${targetRecordId} that "${input.edgeId}" names failed, so the records it reaches cannot be told: ${err instanceof Error ? err.message : String(err)}`, { cause: err });
        }
        logger.warn('[AttioAdapter.getRelated] record-reference target is gone', { edgeId: input.edgeId, targetRecordId });
      }
    }
    return results;
  }

  /**
   * Streaming variant of `getRelated`: Attio's pages walked to the end, each
   * item produced only when it is read — a list-entry page hydrates its
   * parent records one per yielded item, so a traversal that stops early
   * fetches only what it used.
   */
  iterateRelated(input: GetRelatedInput): AsyncIterable<RelatedResult> {
    return iterateRelatedPages((cursor) => this.lazyRelatedPage(input, cursor));
  }

  /** One page of `iterateRelated`, materialised — the paged contract hands
   *  back whole pages, so this hydrates the page it answers. */
  async iterateRelatedPage(input: GetRelatedInput, cursor?: unknown): Promise<RelatedPage> {
    const page = await this.lazyRelatedPage(input, cursor);
    const items: RelatedResult[] = [];
    for await (const item of page.items) items.push(item);
    return { items, ...(page.nextCursor !== undefined ? { nextCursor: page.nextCursor } : {}) };
  }

  /**
   * A meta-edge hop (`adapter-meta → -[:<recordType>]->`) pages Attio's own
   * offset paging, with the offset as the cursor. Other position kinds aren't
   * paged today — they answer the eager `getRelated` read as a single page.
   */
  private async lazyRelatedPage(input: GetRelatedInput, cursor: unknown): Promise<LazyRelatedPage> {
    if (input.direction !== 'outgoing') {
      throw new Error(
        `AttioAdapter.iterateRelated / iterateRelatedPage only support outgoing direction.`,
      );
    }
    if (input.position.recordType === META_RECORD_TYPE) {
      // Meta-root hop: resolve the NATURAL target-type name → internal typeId,
      // matching the eager `getRelated` path.
      await this.failUnlessListsReadable(naturalName(input.fieldId));
      const recordType = (await this.resolver()).collectionTypeId(naturalName(input.fieldId));
      return this.relatedPageFromMeta({
        edgeFieldId: recordType,
        nativeFilter: input.nativeFilter,
        offset: attioPageOffset(cursor),
      });
    }
    return { items: await this.getRelated(input) };
  }

  private async relatedPageFromMeta(input: {
    edgeFieldId: string;
    nativeFilter?: unknown;
    offset: number;
  }): Promise<LazyRelatedPage> {
    const recordType = input.edgeFieldId;

    // Synthetic meta sentinels first — fixed internal ids that can never
    // collide with a workspace object/list name (same ordering rule as
    // `describe`). These types have NO root promise at all (rule 0 — reachable
    // only through their parent record/list). Their entries say readable: false
    // AND writable: false, so no collection exists to typecheck against; a read
    // that still arrives here fails loudly and points at the real path.
    //
    // Notes and Tasks are RECORD-OWNED: they live on the record they belong to,
    // not at the root (the workspace-wide GET /v2/notes + GET /v2/tasks is
    // API-shape, which rule 0 reverses). Reached and created via the record
    // edge.
    if (recordType === ATTIO_NOTE_TYPE_ID) {
      throw new Error(
        `Attio notes live on the record they annotate — hop \`record-[:Notes]->\` ` +
          `(a note is read and created under its record).`,
      );
    }
    if (recordType === ATTIO_TASK_TYPE_ID) {
      throw new Error(
        `Attio tasks live on the record they belong to — hop \`record-[:Tasks]->\` ` +
          `(a task is read and created under its record).`,
      );
    }
    if (recordType === ATTIO_LIST_TYPE_ID) {
      throw new Error(
        `Attio lists live under their parent object — hop \`record-[:Lists]->\`, ` +
          `or read one list's entries via its own collection (\`crm-[:\`<list name>\`]->\`).`,
      );
    }
    if (recordType === ATTIO_COMMENT_TYPE_ID) {
      throw new Error(
        `Attio cannot list comments from the root — comments live on a record's threads. ` +
          `Reach them through the record (\`record-[:Comments]->\`).`,
      );
    }
    if (recordType === ATTIO_FILE_TYPE_ID) {
      throw new Error(
        `Attio cannot list files from the root — a file exists only on its record. ` +
          `Reach them through the record (\`record-[:Files]->\`).`,
      );
    }
    if (recordType === ATTIO_LIST_ENTRY_TYPE_ID) {
      throw new Error(
        `Attio cannot list generic list entries from the root — entries belong to a list. ` +
          `Read a specific list's collection instead.`,
      );
    }

    // Object collection → snapshot. Forward the pushed-down native filter so
    // it can scope the fetch (e.g. "Companies in this list" hits the
    // list-entries endpoint instead of paging every record). Engine
    // post-filters when the residual is non-null; the native filter is at
    // most an early-pruning hint.
    if (await this.structuredIdFor(recordType)) {
      const page = await this.snapshotPage(
        { pipelineInputId: '', recordType, filter: input.nativeFilter },
        input.offset,
      );
      async function* items(): AsyncIterable<RelatedResult> {
        for await (const event of page.events) {
          const payload = event.payload as SourcePosition | undefined;
          if (payload && isStablePosition(payload)) yield { position: payload };
        }
      }
      return { items: items(), ...(page.nextOffset !== undefined ? { nextCursor: page.nextOffset } : {}) };
    }

    // Per-list collection → every entry of the list, as per-list positions.
    // (7_readable_means_readable.md category 3: the per-list roots were
    // published readable with no read behind them.)
    const list = await this.structuredListFor(recordType);
    if (list) return this.listEntriesPageFromRoot(list, input.offset);

    // Unknown name → clean no-op.
    return { items: [] };
  }

  /** Eager collector over `relatedPageFromMeta` — one implementation, so
   *  the paged and eager meta-hop reads can never disagree. */
  private async getRelatedFromMeta(input: {
    edgeFieldId: string;
    nativeFilter?: unknown;
  }): Promise<RelatedResult[]> {
    const results: RelatedResult[] = [];
    const pages = iterateRelatedPages((cursor) =>
      this.relatedPageFromMeta({ ...input, offset: attioPageOffset(cursor) }),
    );
    for await (const result of pages) results.push(result);
    return results;
  }

  /** `record-[:Lists]->` — the lists whose PARENT OBJECT is this record's
   *  (rule 0: lists live under their parent object). Served from the warm
   *  /v2/lists catalog, filtered by the record's object slug — no extra
   *  call. Data shape matches `getListForEvent`; recordType is the NATURAL
   *  name (field reads resolve against it). */
  private async getListsForRecord(position: SourcePosition): Promise<RelatedResult[]> {
    const naturalType = naturalName(position.recordType ?? '');
    const obj = await this.requireStructuredId(naturalType, 'getRelated');
    const lists = await this.warmLists();
    // Land on THIS object's membership type — the same type the `Lists` edge
    // targets — so the declared target and the read positions agree.
    const recordType = listMembershipDisplayName(obj);
    return lists
      .filter((l) => obj.slug !== null && l.parentObjectSlugs.includes(obj.slug))
      .map((list) => ({
        position: makeStablePosition({
          adapterType: this.adapterType,
          recordType,
          recordId: list.id,
          data: { id: list.id, name: list.name },
        }),
      }));
  }

  // ── Note / Task / Comment position minting ──────────────────────────────
  // ONE minting path per synthetic type, shared by every read that lands on
  // it (root collection, record-scoped edge, event hop) — so a Note reads the
  // same wherever it was reached, and every position carries the NATURAL
  // recordType (the resolver's field maps are keyed by displayName; an
  // internal-sentinel recordType like `attio:note` drifts at resolveFieldId).

  private async notePosition(
    note: Awaited<ReturnType<AttioApiClient['listNotesPage']>>[number],
  ): Promise<SourcePosition> {
    const recordType = (await this.resolver()).naturalTypeName(ATTIO_NOTE_TYPE_ID);
    return makeStablePosition({
      adapterType: this.adapterType,
      recordType,
      recordId: note.id.note_id,
      data: {
        title: note.title ?? null,
        content_plaintext: note.content_plaintext ?? null,
        parent_object: note.parent_object ?? null,
        parent_record_id: note.parent_record_id ?? null,
        created_at: note.created_at ?? null,
      },
    });
  }

  private async taskPosition(
    task: Awaited<ReturnType<AttioApiClient['listTasksPage']>>[number],
  ): Promise<SourcePosition> {
    const recordType = (await this.resolver()).naturalTypeName(ATTIO_TASK_TYPE_ID);
    return makeStablePosition({
      adapterType: this.adapterType,
      recordType,
      recordId: task.id.task_id,
      data: {
        content_plaintext: task.content_plaintext ?? null,
        deadline_at: task.deadline_at ?? null,
        is_completed: task.is_completed ?? null,
        completed_at: task.completed_at ?? null,
        created_at: task.created_at ?? null,
      },
    });
  }

  private async commentPosition(
    comment: Awaited<ReturnType<AttioApiClient['getComment']>>,
  ): Promise<SourcePosition> {
    const recordType = (await this.resolver()).naturalTypeName(ATTIO_COMMENT_TYPE_ID);
    // The wire carries the author as an actor `{ type, id }`; the schema's
    // `Author (email)` field speaks email (the same currency the write side
    // accepts), so resolve workspace members here. Best-effort: an
    // unresolvable actor reads as null, never fails the traversal.
    const authorId =
      comment.author?.type === 'workspace-member' && typeof comment.author.id === 'string'
        ? comment.author.id
        : null;
    const author = authorId ? ((await this.memberEmailById()).get(authorId) ?? null) : null;
    return makeStablePosition({
      adapterType: this.adapterType,
      recordType,
      recordId: comment.id.comment_id,
      data: {
        content_plaintext: comment.content_plaintext ?? null,
        author,
        thread_id: comment.thread_id ?? null,
        resolved_at: comment.resolved_at ?? null,
        created_at: comment.created_at ?? null,
      },
    });
  }

  /** workspace-member id → email, one fetch per instance. The read-side
   *  inverse of the write path's email → member resolution (comments carry
   *  actors on the wire, never emails). Failure degrades to an empty map —
   *  authors read as null rather than failing the traversal. */
  private memberEmailsPromise?: Promise<Map<string, string>>;
  private async memberEmailById(): Promise<Map<string, string>> {
    if (!this.memberEmailsPromise) {
      this.memberEmailsPromise = (async () => {
        try {
          const client = await this.getApiClient();
          const members = await client.listWorkspaceMembers();
          return new Map(members.map((m) => [m.id, m.email]));
        } catch (err) {
          logger.warn('[AttioAdapter] failed to list workspace members for author resolution', {
            error: err instanceof Error ? err.message : String(err),
          });
          return new Map<string, string>();
        }
      })();
    }
    return this.memberEmailsPromise;
  }

  /** One page of a root read of one list's entries (`crm-[:`Hot Leads`]->`) —
   *  the list-entries query with no record scope. Position shape matches
   *  `getListEntriesForRecord` (plus `created_at`, the entry's added-at date),
   *  so a per-list node reads the same whether reached from the root or from
   *  its record. */
  private async listEntriesPageFromRoot(list: AttioListInfo, offset: number): Promise<LazyRelatedPage> {
    const client = await this.getApiClient();
    const page = await client.queryListEntriesPage({
      listId: list.id,
      limit: SNAPSHOT_PAGE_SIZE,
      offset,
    });
    const items = page.map((entry) => ({
      position: makeStablePosition({
        adapterType: this.adapterType,
        recordType: list.name,
        recordId: entry.entryId,
        data: {
          created_at: entry.createdAt,
          ...entry.entryValues,
          parent_record_id: entry.parentRecordId,
          parent_object: entry.parentObjectId,
        },
      }),
    }));
    const { nextOffset } = nextSnapshotOffset(offset, page.length);
    return { items, ...(nextOffset !== undefined ? { nextCursor: nextOffset } : {}) };
  }

  /** The record a change is about, as Attio holds it now; none once it is
   *  gone. */
  private async changedRecord(object: AttioObjectInfo, change: unknown): Promise<RelatedResult[]> {
    const recordId = changeFieldOf(change, 'Record');
    if (typeof recordId !== 'string' || recordId === '') return [];
    try {
      const client = await this.getApiClient();
      const record = await client.getRecord({ objectId: object.slug ?? object.id, recordId });
      return [{ position: makeStablePosition({ adapterType: this.adapterType, recordType: object.name, recordId: record.id.record_id, data: record.values }) }];
    } catch (err) {
      if (isHttp404(err)) return [];
      throw err;
    }
  }

  /** True when a position's record type is a list entry — the generic
   *  list-entry meta type (natural `List Entry` or the internal sentinel), or
   *  a per-list type (its display name resolves to a known list). Gates the
   *  list-entry → parent record back-edge and the entry-scoped attachables. */
  private async isListEntryRecordType(recordType: string | null): Promise<boolean> {
    if (recordType === null) return false;
    if ((await this.resolveTypeRef(recordType)) === ATTIO_LIST_ENTRY_TYPE_ID) return true;
    return (await this.structuredListFor(recordType)) !== undefined;
  }

  /**
   * Resolve a list entry's `-[:<Object>]->` back-edge to the record it sits on.
   * HONEST resolution: the entry carries `parent_record_id` + `parent_object`,
   * and only the edge whose object matches `parent_object` resolves — every
   * other object edge (and an entry whose parent object we can't confirm)
   * yields `[]` rather than fetching the wrong-typed record. The materialized
   * position is the parent record, named by the object's display name.
   */
  private async getRecordForListEntry(input: {
    position: SourcePosition;
    targetObject: AttioObjectInfo;
  }): Promise<RelatedResult[]> {
    const data = positionData(input.position);
    const parentRecordId = readDotPath(data, 'parent_record_id');
    const parentObject = readDotPath(data, 'parent_object');
    if (typeof parentRecordId !== 'string' || parentRecordId.length === 0) return [];

    const obj = input.targetObject;
    const matchesObject =
      typeof parentObject === 'string' &&
      (parentObject === obj.slug || parentObject === obj.id || parentObject === obj.name);
    if (!matchesObject) return [];

    const targetTypeId = obj.name;
    const fetchObjectId = obj.slug ?? obj.id;
    const cacheKey = `${this.adapterType}:${targetTypeId}:${parentRecordId}`;
    const cached = this.fetchCache.get(cacheKey);
    if (cached) return [{ position: cached }];

    try {
      const client = await this.getApiClient();
      const record = await client.getRecord({ objectId: fetchObjectId, recordId: parentRecordId });
      const position: SourcePosition = makeStablePosition({
        adapterType: this.adapterType,
        recordType: targetTypeId,
        recordId: record.id.record_id,
        data: record.values,
      });
      this.fetchCache.set(cacheKey, position);
      return [{ position }];
    } catch (err) {
      if (!isHttp404(err)) {
        throw new Error(`AttioAdapter: reading the ${targetTypeId} record ${parentRecordId} a list entry sits on failed: ${err instanceof Error ? err.message : String(err)}`, { cause: err });
      }
      logger.warn('[AttioAdapter.getRelated] the record a list entry sits on is gone', { targetTypeId, parentRecordId });
      return [];
    }
  }

  /**
   * Look up an Attio object by its display name (`"Companies"`). The
   * catalog is keyed by UUID, so we scan values; size is small enough
   * (one entry per object type, typically tens) that a linear scan is
   * fine. Warms the catalog on first call. Returns null when the name
   * doesn't match any object — caller decides whether that's an error.
   */
  private async findObjectByDisplayName(
    displayName: string,
  ): Promise<AttioObjectInfo | null> {
    if (!objectCatalogCache.get(this.teamId)) {
      await this.warmObjects();
    }
    const catalog = objectCatalogCache.get(this.teamId);
    if (!catalog) return null;
    for (const obj of catalog.values()) {
      if (obj.name === displayName) return obj;
    }
    return null;
  }

  /**
   * Resolve a per-list edge name on an external-record position to
   * the matching list. The edge name is the list's display name
   * ("Hot Leads"); the match is scoped to lists whose
   * `parent_object` includes the record's object slug so a record
   * can't accidentally traverse a list of a different parent.
   * Returns null when no list matches — caller falls through to the
   * record-reference path which will throw a clear error.
   */
  private async findPerListEdgeByName(input: {
    recordType: string | null;
    edgeName: string;
  }): Promise<AttioListInfo | null> {
    if (input.recordType === null) return null;
    let lists: AttioListInfo[];
    try {
      lists = await this.warmLists();
    } catch (err) {
      // The record's own edges are read without the lists; only a name that
      // may be a list's fails, with Attio's reason.
      const described = await this.describe(input.recordType);
      if (described?.references.some((r) => r.fieldId === input.edgeName || r.name === input.edgeName)) return null;
      throw err;
    }
    // Resolve the record's object slug from its NATURAL recordType (the
    // object's display name); per-list scoping keys on slug.
    const recordSlug = await this.resolveObjectSlugFromRecordType(
      input.recordType,
    );
    if (!recordSlug) return null;
    return (
      lists.find(
        (l) =>
          l.parentObjectSlugs.includes(recordSlug) && l.name === input.edgeName,
      ) ?? null
    );
  }

  /** Map a record's NATURAL `recordType` (the object's display name) back to
   *  the underlying Attio object UUID via the private name cache. */
  private async resolveObjectIdFromRecordType(
    recordType: string,
  ): Promise<string | null> {
    return (await this.structuredIdFor(recordType))?.id ?? null;
  }

  /** Same as `resolveObjectIdFromRecordType` but returns the slug. Used
   *  for matching against `list.parentObjectSlugs` (which is slug-keyed
   *  per Attio's API). */
  private async resolveObjectSlugFromRecordType(
    recordType: string,
  ): Promise<string | null> {
    return (await this.structuredIdFor(recordType))?.slug ?? null;
  }

  /**
   * Materialize the entries of a record in a list. One position per
   * entry, recordType = the per-list synthetic type id, data = the
   * entry's `entry_values` so per-list field reads (`-[:Hot Leads]->.Stage`)
   * work without an extra fetch. Per-fetch cached so repeated
   * traversals within a single TG evaluation don't re-query.
   */
  private async getListEntriesForRecord(input: {
    record: SourcePosition;
    list: AttioListInfo;
  }): Promise<RelatedResult[]> {
    const recordId = positionRecordId(input.record) ?? '';
    const cacheKey = `${this.adapterType}:list-entries:${input.list.id}:${recordId}`;
    const cached = this.fetchCache.get(cacheKey);
    // Cached single position only when there's one — otherwise re-fetch.
    if (cached) return [{ position: cached }];

    try {
      const client = await this.getApiClient();
      const entries = await client.queryListEntriesForRecord({
        listId: input.list.id,
        recordId,
      });
      const recordType = input.list.name;
      // These entries all sit on `input.record`, so its object is their parent
      // object — stamp it (plus the parent record id) so the entry can hop back
      // up via its `record` edge. Fall back to the entry's own `parent_object`
      // when the record's object slug can't be resolved.
      const recordSlug = await this.resolveObjectSlugFromRecordType(
        input.record.recordType ?? '',
      );
      const results: RelatedResult[] = entries.map((entry) => {
        const position: SourcePosition = makeStablePosition({
          adapterType: this.adapterType,
          recordType,
          recordId: entry.entryId,
          data: {
            ...entry.entryValues,
            parent_record_id: entry.parentRecordId,
            parent_object: recordSlug ?? entry.parentObject ?? null,
          },
        });
        return { position };
      });
      // Cache only when a single entry — otherwise we'd lose the
      // others on cache hit. Common case in CRMs is one entry per
      // (record, list) so this is the hot path.
      if (results.length === 1) {
        this.fetchCache.set(cacheKey, results[0].position);
      }
      return results;
    } catch (err) {
      // An empty answer here reads as "not in the list", and a program that
      // then adds the record makes a second entry.
      if (!isHttp404(err)) {
        throw new Error(`AttioAdapter: reading the entries of the record ${recordId} in the list "${input.list.name}" failed, so whether it is in the list cannot be told: ${err instanceof Error ? err.message : String(err)}`, { cause: err });
      }
      logger.warn('[AttioAdapter.getRelated] the record or the list is gone; no entries', { listId: input.list.id, recordId });
      return [];
    }
  }

  // ── 6a. Opaque-id translation ───────────────────────────────────────────

  /**
   * Render an opaque Attio id (object UUID, list UUID, attribute UUID) as
   * its human-readable name. Powers the editor when migrating an old
   * UUID-shaped AST to its display form, and the runtime translation in
   * `getFieldValue`. Returns null when the id isn't recognized — caller
   * decides whether to fall back to the raw UUID or surface a warning.
   */
  async describeOpaqueId(input: {
    fieldPath: string;
    value: string;
  }): Promise<string | null> {
    // Accepts both the new clean field names (`Object`, `List`) and
    // the legacy Attio-payload paths so old AST values still render
    // through the picker label resolver.
    if (input.fieldPath === 'Object' || input.fieldPath === 'id.object_id') {
      return this.translateObjectIdToName(input.value);
    }
    if (input.fieldPath === 'List' || input.fieldPath === 'id.list_id') {
      return this.translateListIdToName(input.value);
    }
    return null;
  }

  /** Object UUID → display name. Warms the catalog on first call;
   *  subsequent lookups are O(1) against the cache. */
  private async translateObjectIdToName(
    objectId: string,
  ): Promise<string | null> {
    if (!objectCatalogCache.get(this.teamId)) {
      await this.warmObjects();
    }
    const obj = objectCatalogCache.get(this.teamId)?.get(objectId);
    return obj?.name ?? null;
  }

  /** List UUID → display name. Always hits the API on a cache miss
   *  because lists aren't held in a long-lived module cache today;
   *  `getRelated` for the List edge already does this lookup, so the
   *  per-fetch cache absorbs repeated calls inside one evaluation. */
  private async translateListIdToName(listId: string): Promise<string | null> {
    try {
      const client = await this.getApiClient();
      const lists = await client.listLists();
      const match = lists.find((l) => l.id === listId);
      return match?.name ?? null;
    } catch (err) {
      logger.warn('[AttioAdapter.translateListIdToName] failed to resolve list', {
        listId,
        error: err instanceof Error ? err.message : String(err),
      });
      return null;
    }
  }

  /**
   * Resolve every Attio list a record currently belongs to. Iterates the
   * workspace's lists and queries each for entries with parent_record_id
   * matching the record. N+1 in list-count today — fine for typical
   * workspaces (tens of lists) and per-fetch cached so repeated traversal
   * within one evaluation reuses the result.
   */
  private async getListMemberships(input: {
    record: SourcePosition;
  }): Promise<RelatedResult[]> {
    const client = await this.getApiClient();
    const lists = await client.listLists();
    const recordId = positionRecordId(input.record) ?? '';

    const results: RelatedResult[] = [];
    for (const list of lists) {
      const cacheKey = `${this.adapterType}:list-membership:${list.id}:${recordId}`;
      const cached = this.fetchCache.get(cacheKey);
      if (cached) {
        results.push({ position: cached });
        continue;
      }

      const member = await client.isRecordInList({
        listId: list.id,
        recordId,
      });
      if (!member) continue;

      const position: SourcePosition = makeStablePosition({
        adapterType: this.adapterType,
        // NATURAL name, matching every other List position this adapter mints.
        recordType: (await this.resolver()).naturalTypeName(ATTIO_LIST_TYPE_ID),
        recordId: list.id,
        data: { id: list.id, name: list.name },
      });
      this.fetchCache.set(cacheKey, position);
      results.push({ position });
    }
    return results;
  }

  // ── 6b. Filter pushdown ─────────────────────────────────────────────────

  /**
   * Translate a filter expression into Attio's native query shape.
   *
   * Patterns recognized:
   *   • `static: true` (or absent caller) → `{ kind: 'all' }`
   *   • `EXISTS({ steps: [{ edge: __list_membership }], where: list.name = X })`
   *     → resolves the list by name → `{ kind: 'list', listId }`
   *   • `EXISTS({ steps: [{ edge: __list_membership }], where: list.id = X })`
   *     → uses listId directly
   *
   * Anything else returns the original expression as `residual` — the
   * framework throws by default unless the caller opts into client-side
   * fallback. Loud failure prevents the "fetch a million records to filter
   * in memory" footgun.
   */
  async translateFilter(input: {
    expression: Expression;
    entityType: string;
  }): Promise<FilterTranslationResult> {
    const expr = input.expression;

    // No filter / true predicate → all records
    if (expr.type === 'static' && expr.value === true) {
      return { native: { kind: 'all' } satisfies AttioNativeFilter, residual: null };
    }

    // EXISTS list-membership pattern
    if (expr.type === 'exists' && expr.steps.length === 1) {
      const step = expr.steps[0];
      if (
        step.type === 'edge' &&
        step.edgeTypeId === ATTIO_LIST_MEMBERSHIP_FIELD &&
        step.direction === 'outgoing'
      ) {
        const where = expr.where;
        const listId = await this.resolveListIdFromPredicate(where);
        if (listId) {
          return {
            native: { kind: 'list', listId } satisfies AttioNativeFilter,
            residual: null,
          };
        }
      }
    }

    // Equality conjuncts → a records-query filter (chunk 7). Conservative on
    // purpose: a pushed filter must never UNDER-fetch (the engine satisfies the
    // predicate over what comes back, but can't recover records the API never
    // returned). So we push only top-level AND-ed `field == value` conjuncts
    // (and ORs of them) whose field resolves to a real attribute slug;
    // everything else (ranges, NOT, WITHIN, impure) stays in the residual for
    // the engine to satisfy.
    const records = await this.pushdownEqualityFilter(expr, input.entityType);
    if (records !== undefined) {
      return { native: { kind: 'records', filter: records.filter }, residual: records.residual };
    }

    // Default: nothing pushed down. Framework throws unless caller opts in.
    return {
      native: { kind: 'all' } satisfies AttioNativeFilter,
      residual: expr,
    };
  }

  /**
   * Build a records-query filter from the top-level AND-ed `field == value`
   * conjuncts of a WHERE, mapping each field to its Attio attribute slug via
   * the resolver and typing the predicate via the object's attributes (reusing
   * the same builders `resolveEntity` uses in production). Returns `undefined`
   * when nothing equality-shaped is pushable. The residual carries the
   * conjuncts that weren't pushed.
   */
  private async pushdownEqualityFilter(
    expr: Expression,
    entityType: string,
  ): Promise<{ filter: Record<string, unknown>; residual: Expression | null } | undefined> {
    const conjuncts = flattenAndConjuncts(expr);
    const { attrBySlug, slugForField } = await this.attrTypesForObject(entityType);

    const entries: { propTypeId: string; value: unknown; fuzzy: boolean }[] = [];
    const eitherFilters: Record<string, unknown>[] = [];
    const residualConjuncts: Expression[] = [];
    for (const c of conjuncts) {
      // Resolve the WHERE field (written as a slug OR a display name) to its
      // attribute slug. Only a real attribute, an `eq` (or membership of a
      // literal in a multiselect), and a literal are safe to push — anything
      // else stays in the residual so the engine satisfies it (never
      // under-fetch).
      const pushable = pushableEquality(c, slugForField, attrBySlug);
      if (pushable !== undefined) {
        entries.push({ propTypeId: pushable.slug, value: pushable.value, fuzzy: false });
        continue;
      }
      // An OR whose every branch pushes is Attio's `$or` of those branches,
      // as `resolveEntity` asks; one branch Attio cannot answer leaves the
      // whole OR to the engine.
      const branches = c.type === 'logical' && c.op === 'or' ? c.operands.map((operand) => pushableEquality(operand, slugForField, attrBySlug)) : [];
      if (branches.length > 0 && branches.every((branch) => branch !== undefined)) {
        eitherFilters.push({ $or: branches.map((branch) => buildAttioBranchFilter([{ propTypeId: branch.slug, value: branch.value, fuzzy: false }], attrBySlug, [])) });
        continue;
      }
      residualConjuncts.push(c);
    }
    const pieces = [...(entries.length > 0 ? [buildAttioBranchFilter(entries, attrBySlug, [])] : []), ...eitherFilters];
    if (pieces.length === 0) return undefined;

    const filter = pieces.length === 1 ? pieces[0] : { $and: pieces };
    const residual: Expression | null =
      residualConjuncts.length === 0
        ? null
        : residualConjuncts.length === 1
          ? residualConjuncts[0]
          : { type: 'logical', op: 'and', operands: residualConjuncts };
    return { filter, residual };
  }

  /**
   * For one object type: attribute slug → { type } (the typing
   * `buildAttioPredicate` needs), plus a field-name → slug map keyed by both
   * the slug and the display name (normalised), so a WHERE field written either
   * way resolves to the slug.
   */
  private async attrTypesForObject(entityType: string): Promise<{
    attrBySlug: Map<string, { type: string; isMulti: boolean }>;
    slugForField: Map<string, string>;
  }> {
    const attrBySlug = new Map<string, { type: string; isMulti: boolean }>();
    const slugForField = new Map<string, string>();
    // `entityType` is the object's NATURAL name — recover its structured id
    // from the private cache.
    const obj = await this.structuredIdFor(entityType);
    if (!obj) return { attrBySlug, slugForField };
    const client = await this.getApiClient();
    const attrs = await client.listAttributes({ objectId: obj.id });
    for (const attr of attrs) {
      const slug = attr.apiSlug ?? attr.id;
      attrBySlug.set(slug, { type: attr.type, isMulti: attr.isMulti === true });
      slugForField.set(naturalName(slug), slug);
      if (attr.name) slugForField.set(naturalName(attr.name), slug);
    }
    return { attrBySlug, slugForField };
  }

  /** Internal: read a list id out of a `list.name = X` or `list.id = X`
   *  predicate inside an EXISTS body. Returns null when the predicate
   *  shape isn't recognized. */
  private async resolveListIdFromPredicate(
    where: Expression | undefined,
  ): Promise<string | null> {
    if (!where) return null;
    if (where.type !== 'compare' || where.op !== 'eq') return null;

    // Normalize: predicate may be (property, static) or (static, property).
    const propSide =
      where.left.type === 'property' ? where.left
      : where.right.type === 'property' ? where.right
      : null;
    const staticSide =
      where.left.type === 'static' ? where.left
      : where.right.type === 'static' ? where.right
      : null;
    if (!propSide || !staticSide) return null;
    if (typeof staticSide.value !== 'string') return null;

    if (propSide.propertyTypeId === 'id') {
      return staticSide.value;
    }
    if (propSide.propertyTypeId === 'name') {
      const client = await this.getApiClient();
      const lists = await client.listLists();
      const match = lists.find((l) => l.name === staticSide.value);
      return match?.id ?? null;
    }
    return null;
  }

  // ── 4. Collection pages ─────────────────────────────────────────────────

  /** One page of an object's (or list's) records at `offset` — the unit of
   *  Attio's offset paging a paged root read steps by.
   *  The page's listing is fetched up front; its events may be produced
   *  lazily (see `listEntriesSnapshotPage`). `nextOffset` is absent on the
   *  last page. */
  private async snapshotPage(
    input: SnapshotInput,
    offset: number,
  ): Promise<SnapshotPage> {
    const objectId = await this.objectApiIdFor(input.recordType, 'snapshot');
    const native: AttioNativeFilter = parseNativeFilter(input.filter);
    const client = await this.getApiClient();

    if (native.kind === 'all' || native.kind === 'records') {
      return this.recordsSnapshotPage({
        objectId,
        objectType: input.recordType,
        pipelineInputId: input.pipelineInputId,
        client,
        offset,
        ...(native.kind === 'records' ? { filter: native.filter } : {}),
      });
    }
    return this.listEntriesSnapshotPage({
      listId: native.listId,
      objectType: input.recordType,
      pipelineInputId: input.pipelineInputId,
      client,
      offset,
    });
  }

  private async recordsSnapshotPage(input: {
    objectId: string;
    objectType: string;
    pipelineInputId: string;
    client: AttioApiClient;
    offset: number;
    /** A pushed records-query filter (chunk 7) — scopes the fetch server-side
     *  so an unbounded collection WHERE never pages every record. */
    filter?: Record<string, unknown>;
  }): Promise<SnapshotPage> {
    const page =
      input.filter !== undefined
        ? await input.client.queryRecordsWithFilter({
            objectId: input.objectId,
            filter: input.filter,
            limit: SNAPSHOT_PAGE_SIZE,
            offset: input.offset,
          })
        : await input.client.queryRecordsPage({
            objectId: input.objectId,
            limit: SNAPSHOT_PAGE_SIZE,
            offset: input.offset,
          });
    const events = page.map((record) =>
      this.recordToTriggerEvent({
        objectType: input.objectType,
        recordId: record.id.record_id,
        values: record.values,
        pipelineInputId: input.pipelineInputId,
      }),
    );
    return { events, ...nextSnapshotOffset(input.offset, page.length) };
  }

  private async listEntriesSnapshotPage(input: {
    listId: string;
    objectType: string;
    pipelineInputId: string;
    client: AttioApiClient;
    offset: number;
  }): Promise<SnapshotPage> {
    const page = await input.client.queryListEntriesPage({
      listId: input.listId,
      limit: SNAPSHOT_PAGE_SIZE,
      offset: input.offset,
    });
    return { events: this.hydrateListEntries(input, page), ...nextSnapshotOffset(input.offset, page.length) };
  }

  /**
   * Each list entry references a parent record; fetch it for full data — one
   * fetch per event as it is READ, so a consumer that stops early (a LIMIT 1
   * traversal) doesn't hydrate the rest of the page. N+1 — fine for backfill
   * latency, batchable later. An entry with no parent reference can't
   * hydrate a record — skip it.
   */
  private async *hydrateListEntries(
    input: { listId: string; objectType: string; pipelineInputId: string; client: AttioApiClient },
    entries: Awaited<ReturnType<AttioApiClient['queryListEntriesPage']>>,
  ): AsyncIterable<TriggerEvent> {
    for (const entry of entries) {
      if (entry.parentObjectId === null || entry.parentRecordId === null) continue;
      try {
        const record = await input.client.getRecord({
          objectId: entry.parentObjectId,
          recordId: entry.parentRecordId,
        });
        yield this.recordToTriggerEvent({
          objectType: input.objectType,
          recordId: record.id.record_id,
          values: record.values,
          pipelineInputId: input.pipelineInputId,
        });
      } catch (err) {
        // A walk of the list missing an entry would read as the whole list.
        if (!isHttp404(err)) {
          throw new Error(`AttioAdapter: reading the record ${entry.parentRecordId} that the entry ${entry.entryId} of the list ${input.listId} sits on failed: ${err instanceof Error ? err.message : String(err)}`, { cause: err });
        }
        logger.warn('[AttioAdapter.snapshot] the record a list entry sits on is gone', { listId: input.listId, entryId: entry.entryId, parentRecordId: entry.parentRecordId });
      }
    }
  }

  private recordToTriggerEvent(input: {
    objectType: string;
    recordId: string;
    values: Record<string, unknown>;
    pipelineInputId: string;
  }): TriggerEvent {
    return {
      pipelineInputId: input.pipelineInputId,
      adapterType: this.adapterType,
      objectType: input.objectType,
      triggerType: 'snapshot',
      payload: makeStablePosition({
        adapterType: this.adapterType,
        recordType: input.objectType,
        recordId: input.recordId,
        data: input.values,
      }),
      occurredAt: new Date().toISOString(),
    };
  }

  // ── 5. Writes ───────────────────────────────────────────────────────────

  /**
   * Translate a write's NATURAL names to this adapter's internal currency on
   * the first line of each write method: `recordType` (type displayName) →
   * internal typeId (`attio:<slug>`); `fields` keys (field displayNames) →
   * attribute slugs; each parent link's `recordType` → internal typeId and
   * `edgeName` (edge displayName) → the write-edge currency (`edgeWriteName`,
   * which for Attio is the reference attribute slug). The downstream write
   * helpers (`objectApiIdFor`, `partitionFileFields`, `classifyParentLink`)
   * all consume this internal shape.
   */
  private async toInternalWrite<T extends WriteInput>(input: T): Promise<T> {
    const resolver = await this.resolver({ types: [input.recordType] });
    const recordType = await this.resolveTypeRef(input.recordType);
    const naturalType = naturalName(input.recordType);

    const fields: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(input.fields)) {
      fields[resolver.tryFieldId(naturalType, naturalName(key)) ?? key] = value;
    }

    const translateParent = async (link: { recordType: string; externalId: string; edgeName: string }) => ({
      // The parent's type name resolves against THIS adapter's entries
      // (the edge belongs to the from/parent side's type); `resolveTypeRef`
      // accepts a natural name or an already-internal id.
      recordType: await this.resolveTypeRef(link.recordType),
      externalId: link.externalId,
      edgeName:
        resolver.tryEdgeWriteName(naturalName(link.recordType), naturalName(link.edgeName)) ??
        link.edgeName,
    });
    const parentLinks = input.parentLinks
      ? await Promise.all(input.parentLinks.map(translateParent))
      : undefined;

    return { ...input, recordType, fields, parentLinks };
  }

  /**
   * Coerce author-provided values for `actor-reference` ("User") fields into
   * Attio's write shape. Authors set these by EMAIL — a literal, or a
   * claim a host function answers — and Attio's API expects
   * `[{ referenced_actor_type: 'workspace-member', referenced_actor_id }]`. We
   * resolve each email to a workspace member (case-insensitive). An email that
   * matches no member is dropped with a warning rather than sent as a broken
   * value (e.g. an external sender's address can't own a record).
   * Mutates `fields` in place. No-op — and no workspace-member fetch — when the
   * write touches no actor-reference field.
   */
  private async coerceActorReferenceFields(
    recordType: string,
    fields: Record<string, unknown>,
  ): Promise<void> {
    const { attrBySlug } = await this.attrTypesForObject(recordType);
    const actorSlugs = Object.keys(fields).filter(
      (slug) => attrBySlug.get(slug)?.type === 'actor-reference',
    );
    if (actorSlugs.length === 0) return;

    const client = await this.getApiClient();
    const members = await client.listWorkspaceMembers();
    const idByEmail = new Map(members.map((m) => [m.email.toLowerCase(), m.id]));

    for (const slug of actorSlugs) {
      const raw = fields[slug];
      if (raw == null) continue;
      const emails = Array.isArray(raw) ? raw : [raw];
      const refs: { referenced_actor_type: 'workspace-member'; referenced_actor_id: string }[] = [];
      for (const email of emails) {
        if (typeof email !== 'string' || email.trim() === '') continue;
        const memberId = idByEmail.get(email.trim().toLowerCase());
        if (!memberId) {
          logger.warn(
            '[AttioAdapter] actor-reference email did not match a workspace member; dropping value',
            { recordType, field: slug, email },
          );
          continue;
        }
        refs.push({ referenced_actor_type: 'workspace-member', referenced_actor_id: memberId });
      }
      if (refs.length > 0) fields[slug] = refs;
      else delete fields[slug];
    }
  }

  async createRecord(rawInput: WriteInput): Promise<WriteResult> {
    const input = await this.toInternalWrite(rawInput);
    // Per-list types (named by the list's display name) write a list entry
    // attaching the parent record to that list. The lone parent link carries
    // the parent record's externalId + recordType (which we resolve back to
    // its parent_object UUID for the POST body).
    const perList = await this.structuredListFor(input.recordType);
    if (perList) {
      return this.createPerListEntry(input, perList);
    }

    // `write <record>-[:Lists]-> { listName: "…" }` — add the parent record to
    // a NAMED list. The write target type is the generic `List` (the `Lists`
    // edge's target); the specific list rides the body (`listName`, a required
    // enum) because a WHERE on a write edge never reaches the adapter. Resolves
    // the list, then re-homes onto `createPerListEntry` (the record IS the
    // parent).
    if (
      input.recordType === ATTIO_LIST_TYPE_ID ||
      input.recordType.startsWith(ATTIO_LIST_MEMBERSHIP_PREFIX)
    ) {
      return this.createListMembershipFromWrite(input);
    }

    // Notes / Tasks / Comments attach to a record (the write's parent link)
    // but create through their own endpoints.
    if (input.recordType === ATTIO_NOTE_TYPE_ID) return this.createNoteFromWrite(input);
    if (input.recordType === ATTIO_TASK_TYPE_ID) return this.createTaskFromWrite(input);
    if (input.recordType === ATTIO_COMMENT_TYPE_ID) return this.createCommentFromWrite(input);
    if (input.recordType === ATTIO_FILE_TYPE_ID) return this.createFileFromWrite(input);
    // The legacy generic list-entry type is no longer published writable
    // (list writes go through the dynamic PER-LIST entry types, handled by
    // createPerListEntry above) — an author reaching here bypassed the schema.
    if (input.recordType === ATTIO_LIST_ENTRY_TYPE_ID) {
      throw new Error(
        `AttioAdapter.createRecord: the generic "List Entry" type is not writable — ` +
          `write to the specific list's own entry type instead (each list appears as ` +
          `its own writable type in the schema).`,
      );
    }

    const client = await this.getApiClient();
    const objectId = await this.objectApiIdFor(input.recordType, 'createRecord');
    // File-kind values can't ride the records values envelope — Attio's
    // /v2/files/upload attaches files to a record as a whole and requires
    // the record to already exist. Split them out, create the record from the
    // remaining fields, then upload each file against the new record id.
    const { recordFields, fileRefs } = partitionFileFields(input.fields);
    // Before anything is sent: a file that cannot be declared would fail after the record was written.
    for (const ref of fileRefs) fileUploadOf({ ref, host: this.host, operation: 'createRecord' });
    // Record→record relationships (e.g. Person → Company): wire every edge
    // the record was authored under — one for an ordinary linked write, N
    // for a tuple-path multi-parent create. References living on the CHILD
    // fold into this create's payload (N reference fields on one POST);
    // references living on the PARENT link after the create.
    const links: ParentLinkClassification[] = [];
    const unlinked: { recordType: string; externalId: string; edgeName: string }[] = [];
    for (const parentLink of writeParentLinks(input)) {
      const link = await this.classifyParentLink({
        childRecordType: input.recordType,
        parentLink,
      });
      if (link) links.push(link);
      else unlinked.push(parentLink);
    }
    for (const link of links) {
      if (link.kind === 'child-ref') recordFields[link.fieldSlug] = link.value;
    }
    await this.coerceActorReferenceFields(input.recordType, recordFields);
    const record = await client.createRecord({ objectId, fields: recordFields });
    await afterTheWrite(`created the record ${record.id.record_id}`, async () => {
      for (const link of links) {
        if (link.kind === 'parent-ref') {
          await this.linkParentReference({ link, childRecordId: record.id.record_id });
        }
      }
      await this.uploadFileRefs({
        objectSlug: objectId,
        recordId: record.id.record_id,
        fileRefs,
        operation: 'createRecord',
      });
      // The link is part of what the program wrote: a success would say it was
      // made, and a retry would create the record a second time.
      for (const parent of unlinked) {
        throw new Error(
          `the link to its parent ${naturalName(parent.recordType)} record ${parent.externalId} through "${parent.edgeName}" was not made, ` +
            `because "${parent.edgeName}" is a record reference on neither ${naturalName(input.recordType)} nor ${naturalName(parent.recordType)}. ` +
            `The ${naturalName(input.recordType)} record ${record.id.record_id} exists without that link; writing it again would create a second one.`,
        );
      }
    });
    const data = flattenAttioRecordValues(record.values as Record<string, unknown>);
    if (record.web_url) data.url = record.web_url;
    return {
      adapterType: ATTIO_ADAPTER_TYPE,
      externalId: record.id.record_id,
      url: record.web_url ?? undefined,
      data,
    };
  }

  /**
   * Upload each `FileRef`-valued field's bytes to an existing Attio record via
   * /v2/files/upload. Attio's file model is record-level, not per-attribute:
   * the upload form carries `object` + `record_id` (not an attribute slug), so
   * the file attaches to the record and the attribute name a `file`-kind field
   * was mapped to is not addressable here. No-op when there are no file refs.
   *
   * Attio file-on-write (file-as-attribute)
   */
  private async uploadFileRefs(input: {
    objectSlug: string;
    recordId: string;
    fileRefs: FileRef[];
    operation: FileWriteOperation;
    /** Told after each upload Attio took. */
    uploaded?: () => void;
  }): Promise<void> {
    if (input.fileRefs.length === 0) return;
    const client = await this.getApiClient();
    for (const ref of input.fileRefs) {
      const upload = fileUploadOf({ ref, host: this.host, operation: input.operation });
      await client.uploadFile({
        ...upload,
        objectSlug: input.objectSlug,
        recordId: input.recordId,
      });
      input.uploaded?.();
    }
  }

  /**
   * Write a list entry. The list is resolved (by the action's NATURAL
   * `recordType`, the list's display name) by the caller and handed in;
   * resolves the parent record's `parent_object` from the lone parent link's
   * recordType (must be a record action — list entries can only attach to
   * records).
   */
  /** Required-string accessor for the note/task/comment creates: the schema
   *  marks these fields `required`, but a movement can still produce a blank
   *  at runtime — reject it with the field's name rather than sending Attio
   *  an invalid body. */
  private requireStringField(input: WriteInput, fieldId: string): string {
    const raw = input.fields[fieldId];
    const value = typeof raw === 'string' ? raw.trim() : '';
    if (value === '') {
      throw new Error(
        `AttioAdapter.createRecord(${input.recordType}): field "${fieldId}" is required and must be a non-empty string.`,
      );
    }
    return value;
  }

  /** The single record a note/comment attaches to, from the write's parent
   *  link, resolved to Attio's (object slug, record id) pair. */
  private async requireAttachmentParent(
    input: WriteInput,
    what: string,
  ): Promise<{ objectSlug: string; recordId: string }> {
    const parents = writeParentLinks(input);
    if (parents.length !== 1) {
      throw new Error(
        parents.length === 0
          ? `AttioAdapter.createRecord(${input.recordType}): ${what} must be authored as a child of a record action — the parent link supplies the record it attaches to.`
          : `AttioAdapter.createRecord(${input.recordType}): ${what} attaches to exactly ONE record — it cannot carry ${parents.length} parent links.`,
      );
    }
    const parent = parents[0];
    const objectSlug = await this.resolveObjectSlugFromRecordType(parent.recordType);
    if (!objectSlug) {
      throw new Error(
        `AttioAdapter.createRecord(${input.recordType}): parent action's recordType "${parent.recordType}" doesn't resolve to a known Attio object.`,
      );
    }
    return { objectSlug, recordId: parent.externalId };
  }

  /** POST /v2/notes — parent record from the write's parent link, title +
   *  content from the write's fields. */
  private async createNoteFromWrite(input: WriteInput): Promise<WriteResult> {
    const parent = await this.requireAttachmentParent(input, 'a note');
    const title = this.requireStringField(input, 'title');
    const content = this.requireStringField(input, 'content_plaintext');
    const client = await this.getApiClient();
    const note = await client.createNote({
      parentObject: parent.objectSlug,
      parentRecordId: parent.recordId,
      title,
      content,
      format: 'plaintext',
    });
    return {
      adapterType: ATTIO_ADAPTER_TYPE,
      externalId: note.id.note_id,
      data: {
        title,
        content_plaintext: content,
        parent_object: parent.objectSlug,
        parent_record_id: parent.recordId,
      },
    };
  }

  /** POST /v2/files/upload — `write record-[:Files]->` attaches the File
   *  field's bytes to the parent record. Mirrors the Note/Task/Comment shape:
   *  a parent-linked create through its own endpoint. */
  private async createFileFromWrite(input: WriteInput): Promise<WriteResult> {
    const parent = await this.requireAttachmentParent(input, 'a file');
    const value = input.fields['data'];
    if (!isFileValue(value)) {
      throw new Error(
        `AttioAdapter.createRecord(File): the "File" field must carry a file value ` +
          `(an attachment's \`File\` read, or FILE(...)) — got ${typeof value}.`,
      );
    }
    const upload = fileUploadOf({ ref: value, host: this.host, operation: 'createRecord' });
    const client = await this.getApiClient();
    const uploaded = await client.uploadFile({
      ...upload,
      objectSlug: parent.objectSlug,
      recordId: parent.recordId,
    });
    return {
      adapterType: ATTIO_ADAPTER_TYPE,
      externalId: uploaded.fileId,
      data: {
        id: uploaded.fileId,
        name: uploaded.name,
        contentType: uploaded.contentType,
        parent_object: parent.objectSlug,
        parent_record_id: parent.recordId,
      },
    };
  }

  /** POST /v2/tasks — every parent link becomes a linked record (Attio tasks
   *  link N records); content required, deadline optional. */
  private async createTaskFromWrite(input: WriteInput): Promise<WriteResult> {
    const content = this.requireStringField(input, 'content_plaintext');
    const linkedRecords: { targetObject: string; targetRecordId: string }[] = [];
    for (const parent of writeParentLinks(input)) {
      const objectSlug = await this.resolveObjectSlugFromRecordType(parent.recordType);
      if (!objectSlug) {
        throw new Error(
          `AttioAdapter.createRecord(${input.recordType}): parent action's recordType "${parent.recordType}" doesn't resolve to a known Attio object.`,
        );
      }
      linkedRecords.push({ targetObject: objectSlug, targetRecordId: parent.externalId });
    }
    const rawDeadline = input.fields['deadline_at'];
    const deadlineAt =
      rawDeadline instanceof Date
        ? rawDeadline.toISOString()
        : typeof rawDeadline === 'string' && rawDeadline.trim() !== ''
          ? rawDeadline.trim()
          : null;
    const client = await this.getApiClient();
    const task = await client.createTask({
      content,
      assignees: [],
      linkedRecords,
      deadlineAt,
    });
    return {
      adapterType: ATTIO_ADAPTER_TYPE,
      externalId: task.id.task_id,
      data: {
        content_plaintext: content,
        ...(deadlineAt ? { deadline_at: deadlineAt } : {}),
        is_completed: false,
      },
    };
  }

  /** POST /v2/comments — Attio requires a workspace-member author, set by
   *  EMAIL (the `author` field). Target
   *  is the parent record's thread (new) or an explicit `thread_id` (reply). */
  private async createCommentFromWrite(input: WriteInput): Promise<WriteResult> {
    const content = this.requireStringField(input, 'content_plaintext');
    const authorEmail = this.requireStringField(input, 'author');

    const client = await this.getApiClient();
    const members = await client.listWorkspaceMembers();
    const member = members.find(
      (m) => m.email.toLowerCase() === authorEmail.toLowerCase(),
    );
    if (!member) {
      throw new Error(
        `AttioAdapter.createRecord(${input.recordType}): author "${authorEmail}" does not match any Attio workspace member. Comments must be authored by a workspace member — map the "author" field to a member's email.`,
      );
    }

    const rawThreadId = input.fields['thread_id'];
    const threadId =
      typeof rawThreadId === 'string' && rawThreadId.trim() !== ''
        ? rawThreadId.trim()
        : undefined;

    const comment = threadId
      ? await client.createComment({
          content,
          authorWorkspaceMemberId: member.id,
          threadId,
        })
      : await (async () => {
          const parent = await this.requireAttachmentParent(input, 'a comment');
          return client.createComment({
            content,
            authorWorkspaceMemberId: member.id,
            record: { object: parent.objectSlug, recordId: parent.recordId },
          });
        })();

    return {
      adapterType: ATTIO_ADAPTER_TYPE,
      externalId: comment.id.comment_id,
      data: {
        content_plaintext: comment.content_plaintext ?? content,
        ...(comment.thread_id ? { thread_id: comment.thread_id } : {}),
        ...(comment.created_at ? { created_at: comment.created_at } : {}),
      },
    };
  }

  /**
   * `write <record>-[:Lists]-> { listName: "VC Deal Flow" }` — the single
   * list-write surface on every object record. The write's subject (the parent
   * record) is the thing being added; the target list is NAMED in the body
   * under `ATTIO_LIST_NAME_FIELD` (the required write-only enum), never a WHERE
   * (a WHERE on a write edge is dropped by the engine before the adapter runs).
   * Resolves the list, strips the selector, and delegates to the shared
   * `createPerListEntry` (the record parent + `createListEntry` call). Any
   * remaining body fields would be list-scoped ENTRY VALUES — re-resolved
   * against the RESOLVED list's own attributes; today the generic `List` write
   * shape is CLOSED to `listName`, so the checker rejects extra fields (a
   * list's per-list entry schema can't be typed from the generic edge — see
   * plan 9's discriminated-write assessment), and this loop is a no-op in
   * practice. It stays so the adapter never silently drops a value that does
   * arrive (a non-checked path, or a future discriminated write shape).
   */
  private async createListMembershipFromWrite(input: WriteInput): Promise<WriteResult> {
    const rawListName = input.fields[ATTIO_LIST_NAME_FIELD];
    if (typeof rawListName !== 'string' || rawListName.trim() === '') {
      throw new Error(
        `AttioAdapter.createRecord: adding a record to a list needs the list named — set the ` +
          `"${ATTIO_LIST_NAME_FIELD}" field to the list's name ` +
          `(write <record>-[:Lists]-> { ${ATTIO_LIST_NAME_FIELD}: "VC Deal Flow" }).`,
      );
    }
    const list = await this.structuredListFor(rawListName.trim());
    if (!list) {
      throw new Error(
        `AttioAdapter.createRecord: no Attio list named "${rawListName.trim()}" — ` +
          `check the "${ATTIO_LIST_NAME_FIELD}" value against the workspace's lists.`,
      );
    }
    const resolver = await this.resolver({ types: [list.name] });
    const listType = naturalName(list.name);
    const entryValues: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(input.fields)) {
      if (key === ATTIO_LIST_NAME_FIELD) continue;
      entryValues[resolver.tryFieldId(listType, naturalName(key)) ?? key] = value;
    }
    return this.createPerListEntry({ ...input, fields: entryValues }, list);
  }

  private async createPerListEntry(input: WriteInput, list: AttioListInfo): Promise<WriteResult> {
    const parents = writeParentLinks(input);
    if (parents.length !== 1) {
      throw new Error(
        parents.length === 0
          ? `AttioAdapter.createRecord(${input.recordType}): list entries must be authored as a child of a record action — a parent link is required so we know which record to attach to.`
          : `AttioAdapter.createRecord(${input.recordType}): a list entry attaches exactly ONE record to the list — it cannot carry ${parents.length} parent links.`,
      );
    }
    const parentLink = parents[0];
    const parentObjectId = await this.resolveObjectIdFromRecordType(
      parentLink.recordType,
    );
    if (!parentObjectId) {
      throw new Error(
        `AttioAdapter.createRecord(${input.recordType}): parent action's recordType "${parentLink.recordType}" doesn't resolve to a known Attio object — can't populate parent_object on the list entry.`,
      );
    }
    const client = await this.getApiClient();
    const result = await client.createListEntry({
      listId: list.id,
      parentObjectId,
      parentRecordId: parentLink.externalId,
      entryValues: input.fields,
    });
    return { adapterType: ATTIO_ADAPTER_TYPE, externalId: result.entryId, data: {} };
  }

  /**
   * Classify a record→record `parentLink` so the right side carries the
   * reference. Attio reference attributes are single-directional, so the
   * edge the child was authored under (`parentLink.edgeName`) may live on
   * either object:
   *   • child-ref  — the attribute is on the CHILD, pointing at the parent
   *     (the canonical CRM shape, e.g. a Person's "Company"). Set during the
   *     child's own create/update.
   *   • parent-ref — the attribute is on the PARENT, pointing at the child
   *     (e.g. a Company's "Team"). Linked by updating the parent afterwards.
   * Returns null when the edge resolves to neither: the caller fails the
   * write by name (`createRecord`) or answers `unsupported` (`updateRecord`).
   */
  private async classifyParentLink(input: {
    childRecordType: string;
    parentLink: { recordType: string; externalId: string; edgeName: string };
  }): Promise<ParentLinkClassification | null> {
    const client = await this.getApiClient();
    const edge = input.parentLink.edgeName;
    const isRefAttr = (a: AttioAttribute) => matchesReferenceAttribute(a, edge);

    const childObjectId = await this.resolveObjectIdFromRecordType(input.childRecordType);
    const parentObjectSlug = await this.resolveObjectSlugFromRecordType(
      input.parentLink.recordType,
    );
    if (childObjectId && parentObjectSlug) {
      const childAttrs = await client.listAttributes({ objectId: childObjectId });
      const childRef = childAttrs.find(isRefAttr);
      if (childRef) {
        return {
          kind: 'child-ref',
          fieldSlug: childRef.apiSlug ?? childRef.id,
          value: [
            { target_object: parentObjectSlug, target_record_id: input.parentLink.externalId },
          ],
        };
      }
    }

    const parentObjectId = await this.resolveObjectIdFromRecordType(input.parentLink.recordType);
    const childObjectSlug = await this.resolveObjectSlugFromRecordType(input.childRecordType);
    if (parentObjectId && childObjectSlug) {
      const parentAttrs = await client.listAttributes({ objectId: parentObjectId });
      const parentRef = parentAttrs.find(isRefAttr);
      if (parentRef) {
        return {
          kind: 'parent-ref',
          parentObjectId,
          parentRecordId: input.parentLink.externalId,
          fieldSlug: parentRef.apiSlug ?? parentRef.id,
          isMulti: parentRef.isMulti,
          childObjectSlug,
        };
      }
    }

    return null;
  }

  /**
   * Case `parent-ref`: link the child onto the parent's reference attribute.
   * For a multi-value attribute we read-modify-write to union the child in
   * (Attio PATCH replaces the whole list), so existing links survive.
   *
   * Returns whether the association was MADE here — false when the parent
   * already pointed at this child. A single-value attribute is set without a
   * read, so it can only report the write it performed.
   */
  private async linkParentReference(input: {
    link: Extract<ParentLinkClassification, { kind: 'parent-ref' }>;
    childRecordId: string;
  }): Promise<boolean> {
    const client = await this.getApiClient();
    const { parentObjectId, parentRecordId, fieldSlug, isMulti, childObjectSlug } = input.link;
    const childRef = { target_object: childObjectSlug, target_record_id: input.childRecordId };

    let value: Array<{ target_object: string; target_record_id: string }> = [childRef];
    if (isMulti) {
      const current = await client.getRecord({ objectId: parentObjectId, recordId: parentRecordId });
      const existing = extractReferenceTargets(
        (current.values as Record<string, unknown> | undefined)?.[fieldSlug],
      );
      if (existing.some((r) => r.target_record_id === input.childRecordId)) return false; // already linked
      value = [...existing, childRef];
    }
    await client.updateRecord({
      objectId: parentObjectId,
      recordId: parentRecordId,
      fields: { [fieldSlug]: value },
    });
    return true;
  }

  async updateRecord(rawInput: UpdateInput): Promise<UpdateResult> {
    const input = await this.toInternalWrite(rawInput);
    const client = await this.getApiClient();
    const objectId = await this.objectApiIdFor(input.recordType, 'updateRecord');
    // Same split as createRecord — file values upload separately. The record
    // already exists here, so the upload order relative to the patch doesn't
    // matter; we patch the scalar fields first, then attach the files.
    const { recordFields, fileRefs } = partitionFileFields(input.fields);
    // Before anything is sent: a file that cannot be declared would fail after the record was written.
    for (const ref of fileRefs) fileUploadOf({ ref, host: this.host, operation: 'updateRecord' });
    // Wire the parent relationship the same way createRecord does — a matched
    // (vs newly-created) child still needs its edge(s) to the parent(s) set.
    // A linked write carries one parent, a tuple write N; both ride
    // `parentLinks`, so iterate the list exactly like the create branch.
    //
    // A parent whose edge is a reference attribute on NEITHER side cannot be
    // wired at all (`classifyParentLink` answers null). Dropping it quietly
    // would report an attach nobody made, so the write says `unsupported` and
    // the engine fails it.
    const links: ParentLinkClassification[] = [];
    let association: ParentAssociation = 'none';
    for (const parentLink of writeParentLinks(input)) {
      const link = await this.classifyParentLink({
        childRecordType: input.recordType,
        parentLink,
      });
      if (link) links.push(link);
      else association = 'unsupported';
    }
    for (const link of links) {
      if (link.kind === 'child-ref') recordFields[link.fieldSlug] = link.value;
    }
    await this.coerceActorReferenceFields(input.recordType, recordFields);
    // NOT-FOUND contract (3b): a PATCH to a record Attio no longer has 404s.
    // Surface the typed signal so the engine's bind self-heal re-mints.
    //
    // A parent-only attach reaches here with NOTHING of the record's own to
    // change — a matched child whose fields all already hold the written
    // values, hung off its parent. Patching an empty value bag would be a
    // write that changes nothing; read the record instead, so the handle
    // still carries the target's computed values and a deleted record still
    // 404s into the self-heal.
    let record: Awaited<ReturnType<typeof client.updateRecord>>;
    try {
      record =
        Object.keys(recordFields).length === 0
          ? await client.getRecord({ objectId, recordId: input.externalId })
          : await client.updateRecord({
              objectId,
              recordId: input.externalId,
              fields: recordFields,
            });
    } catch (e) {
      if (isHttp404(e)) return UPDATE_NOT_FOUND;
      throw e;
    }
    // A child-ref parent rode the PATCH above (Attio replaces the whole value,
    // so there is no read that would separate "was already pointing here" from
    // "now points here" without a second call) — the write happened, so it
    // reports `made`. A parent-ref knows, because it reads the parent's current
    // targets before unioning the child in.
    let anyMade = links.some((l) => l.kind === 'child-ref');
    const rest = async (wrote: () => void): Promise<void> => {
      for (const link of links) {
        if (link.kind === 'parent-ref') {
          const made = await this.linkParentReference({ link, childRecordId: input.externalId });
          if (made) {
            anyMade = true;
            wrote();
          }
        }
      }
      await this.uploadFileRefs({
        objectSlug: objectId,
        recordId: input.externalId,
        fileRefs,
        operation: 'updateRecord',
        uploaded: wrote,
      });
    };
    if (Object.keys(recordFields).length === 0) await fromTheFirstWrite(`changed the links or files of the record ${input.externalId}`, rest);
    else await afterTheWrite(`updated the record ${input.externalId}`, () => rest(() => {}));
    if (association !== 'unsupported' && links.length > 0) {
      association = anyMade ? 'made' : 'already';
    }
    const data = flattenAttioRecordValues(record.values as Record<string, unknown>);
    if (record.web_url) data.url = record.web_url;
    return {
      adapterType: ATTIO_ADAPTER_TYPE,
      externalId: input.externalId,
      url: record.web_url ?? undefined,
      data,
      association,
    };
  }

  // ── 5b. linkRecords — assert a record→record reference between two
  //       existing records (the movement engine's standalone edge assert).

  /**
   * The edge resolves against the FROM side: `edgeName` must be a
   * record-reference attribute (apiSlug or id — the currencies `describe`
   * publishes as reference fieldIds) on the from record's object, pointing
   * at the to record. Cardinality comes from the same attribute catalog
   * `describe()` projects (`isMulti` ⇒ `cardinality: 'many'`): a
   * multi-value reference unions the target in via read-modify-write
   * (Attio PATCH replaces the whole list, so existing links survive — the
   * `linkParentReference` pattern); a single-value reference is set,
   * replacing any previous target. An already-linked pair is a no-op
   * (`created: false`).
   */
  async linkRecords(input: LinkRecordsInput): Promise<LinkRecordsResult> {
    const client = await this.getApiClient();
    // NATURAL → internal on the first line: endpoint type names → internal
    // typeIds; the edge name (belonging to the FROM type) → its write
    // currency (the reference attribute slug). The resolved currencies feed
    // the from/to object lookups + the reference-attribute match below.
    const { fromRecordType, toRecordType, edgeName } = await this.resolveLinkInput(input);
    const fromObjectId = await this.resolveObjectIdFromRecordType(fromRecordType);
    if (!fromObjectId) {
      throw new Error(
        `AttioAdapter.linkRecords: "${input.from.recordType}" doesn't resolve to a known Attio object.`,
      );
    }
    const toObjectSlug = await this.resolveObjectSlugFromRecordType(toRecordType);
    if (!toObjectSlug) {
      throw new Error(
        `AttioAdapter.linkRecords: "${input.to.recordType}" doesn't resolve to a known Attio object.`,
      );
    }
    const attrs = await client.listAttributes({ objectId: fromObjectId });
    const ref = attrs.find((a) => matchesReferenceAttribute(a, edgeName));
    if (!ref) {
      throw new Error(
        `AttioAdapter.linkRecords: "${input.edgeName}" is not a record-reference attribute on "${input.from.recordType}" — a standalone link walks a reference field of the from-side record.`,
      );
    }
    const fieldSlug = ref.apiSlug ?? ref.id;
    const current = await client.getRecord({
      objectId: fromObjectId,
      recordId: input.from.externalId,
    });
    const existing = extractReferenceTargets(
      (current.values as Record<string, unknown> | undefined)?.[fieldSlug],
    );
    if (existing.some((r) => r.target_record_id === input.to.externalId)) {
      return { created: false };
    }
    const target = { target_object: toObjectSlug, target_record_id: input.to.externalId };
    const value = ref.isMulti ? [...existing, target] : [target];
    await client.updateRecord({
      objectId: fromObjectId,
      recordId: input.from.externalId,
      fields: { [fieldSlug]: value },
    });
    return { created: true };
  }

  /**
   * Sever a record→record reference — the inverse of `linkRecords`, same
   * read-modify-write shape: resolve the reference attribute on the FROM
   * side, read its current targets, and PATCH the field back without the
   * to-record (a multi-value reference keeps its other links; a
   * single-value reference is cleared). A pair that isn't linked is an
   * idempotent no-op (`removed: false`).
   */
  /** Translate a link/unlink assert's NATURAL names to internal currency:
   *  both endpoint type names → internal typeIds and the FROM-side edge name
   *  → its write currency (the reference attribute slug). */
  private async resolveLinkInput(input: LinkRecordsInput): Promise<{
    fromRecordType: string;
    toRecordType: string;
    edgeName: string;
  }> {
    const resolver = await this.resolver({ types: [input.from.recordType] });
    return {
      fromRecordType: await this.resolveTypeRef(input.from.recordType),
      toRecordType: await this.resolveTypeRef(input.to.recordType),
      edgeName:
        resolver.tryEdgeWriteName(
          naturalName(input.from.recordType),
          naturalName(input.edgeName),
        ) ?? input.edgeName,
    };
  }

  async unlinkRecords(input: UnlinkRecordsInput): Promise<UnlinkRecordsResult> {
    const client = await this.getApiClient();
    const { fromRecordType, edgeName } = await this.resolveLinkInput(input);
    const fromObjectId = await this.resolveObjectIdFromRecordType(fromRecordType);
    if (!fromObjectId) {
      throw new Error(
        `AttioAdapter.unlinkRecords: "${input.from.recordType}" doesn't resolve to a known Attio object.`,
      );
    }
    const attrs = await client.listAttributes({ objectId: fromObjectId });
    const ref = attrs.find((a) => matchesReferenceAttribute(a, edgeName));
    if (!ref) {
      throw new Error(
        `AttioAdapter.unlinkRecords: "${input.edgeName}" is not a record-reference attribute on "${input.from.recordType}" — a standalone unlink walks a reference field of the from-side record.`,
      );
    }
    const fieldSlug = ref.apiSlug ?? ref.id;
    const current = await client.getRecord({
      objectId: fromObjectId,
      recordId: input.from.externalId,
    });
    const existing = extractReferenceTargets(
      (current.values as Record<string, unknown> | undefined)?.[fieldSlug],
    );
    const remaining = existing.filter((r) => r.target_record_id !== input.to.externalId);
    if (remaining.length === existing.length) {
      return { removed: false };
    }
    await client.updateRecord({
      objectId: fromObjectId,
      recordId: input.from.externalId,
      fields: { [fieldSlug]: remaining },
    });
    return { removed: true };
  }

  /** Delete a record via Attio's DELETE endpoint (the API client's
   *  `deleteRecord`). Attio cleans up the record's own references; no
   *  mutation events are emitted (echoes come back via webhooks). */
  async deleteRecord(input: DeleteInput): Promise<DeleteResult> {
    const client = await this.getApiClient();
    // `recordType` is the NATURAL object name → recover its slug/UUID from the
    // private name cache.
    const objectId = await this.objectApiIdFor(input.recordType, 'deleteRecord');
    await client.deleteRecord({ objectId, recordId: input.externalId });
    return {};
  }

  // ── 6. readRecord — supports no-op detection ────────────────────────────

  async readRecord(input: ReadInput): Promise<Record<string, unknown> | null> {
    try {
      const client = await this.getApiClient();
      // `recordType` is the NATURAL object name → recover its slug/UUID from
      // the private name cache.
      const objectId = await this.objectApiIdFor(input.recordType, 'readRecord');
      const record = await client.getRecord({
        objectId,
        recordId: input.externalId,
      });
      return record.values as Record<string, unknown>;
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      if (message.includes('404')) return null;
      throw err;
    }
  }

  /**
   * Build the `attio:file` records for a record position — scanned out of the
   * record's value envelope (file values appear as `[{ file_id, ... }]` arrays
   * under attribute slots). Reached via `record-[:Files]->` (`getRelated`).
   * Returns the parsed file metadata keyed by the `attio:file` descriptor's
   * field ids (`id` / `name` / `contentType` / `url`); `getFieldValue`'s
   * `File` field turns each into a byte-bearing `FileRef`.
   */
  private resolveFileRefs(position: SourcePosition): AttioFileRecord[] {
    if (!isStablePosition(position)) return [];
    if (position.adapterType !== this.adapterType) return [];
    const data = positionData(position) as Record<string, unknown> | null | undefined;
    if (!data) return [];

    const files: AttioFileRecord[] = [];
    for (const raw of Object.values(data)) {
      if (!Array.isArray(raw)) continue;
      for (const entry of raw) {
        const file = parseAttioFileEntry(entry);
        if (!file) continue;
        files.push({
          id: file.fileId,
          name: file.name,
          contentType: file.contentType,
          url: file.url,
        });
      }
    }
    return files;
  }

  /**
   * The `File` primitive for an Attio file record — a `FileRef` descriptor
   * naming this instance (its credential) as the owner and the raw Attio file
   * id as the handle, redeemed through `resolveFileRef`. Returns null when the
   * record carries no file id. Mirrors `slackFileRef`.
   */
  private attioFileRef(record: AttioFileRecord | null): FileRef | null {
    if (!record?.id) return null;
    const id = record.id;
    const contentType = record.contentType ?? undefined;
    return {
      __brand: 'FileRef',
      name: record.name ?? undefined,
      contentType,
      // The host names the install that owns it (its credential); the module
      // knows only its own type and Attio's file id.
      source: ownedFileSource({ adapterType: this.adapterType, handle: id }),
    };
  }

  /** The module's `resolveFileRef` (see `attio_module.ts`): the answer is Attio's download body, which the kit stores through the host, so nothing here holds the file. */
  async download(input: { ref: FileRef }): Promise<{ source: ReadableStream<Uint8Array>; contentType?: string; size?: number }> {
    const handle = fileHandle(input.ref);
    if (!handle) {
      throw new Error('AttioAdapter.resolveFileRef: FileRef has no source handle to resolve.');
    }
    const client = await this.getApiClient();
    const { body, size, contentType } = await client.downloadFile({ fileId: handle });
    const type = contentType ?? input.ref.contentType;
    return { source: body, ...(size === undefined ? {} : { size }), ...(type === undefined || type === null ? {} : { contentType: type }) };
  }

  // ── 7. File read / write ────────────────────────────────────────────────
  //
  // READ side (symmetric with the write): a record's file-shaped attribute
  // values are surfaced as `attio:file` positions via `record-[:Files]->`
  // (`resolveFileRefs`, reached from `getRelated`). Attio's attribute
  // catalogue (lf-platform's apps/api/src/adapters/attio/interface.ts) doesn't enumerate a
  // file kind, so detection is by value shape (`parseAttioFileEntry`), not
  // attribute type — keeping the adapter tolerant of file-bearing attributes
  // whose enum hasn't been wired through. Each file's `File` field returns a
  // `FileRef` descriptor (`attioFileRef`) that `resolveFileRef` redeems via
  // `GET /v2/files/{file_id}/download` — the SAME credential the write path
  // uploads with.
  //
  // Writes go through /v2/files/upload (`uploadFile`), which attaches a
  // binary to a record globally (Attio's file model isn't per-field —
  // upload-and-link is its only primitive). The target record is resolved
  // via the linked_object bridge for the TargetRef's nodeId; absence of a
  // bridge means we have no Attio anchor to attach to and the write is
  // logged + no-op'd. Non-FILE resources are no-op'd outright (Attio has
  // no general resource sink for URL/TEXT — those live in notes/comments,
  // explicitly out of scope per R4c).
  //
  // PropertyEvidence + Facts are dropped on the floor — the brief leaves
  // comment-evidence writing as a no-op unless trivial, and Attio has no
  // native fact storage to mirror the KG's `extraction_fact` table.

  // File-on-write (`4d_resources.md`): a `file`-kind field's value is a
  // `FileRef`, uploaded by createRecord/updateRecord via `uploadFileRefs`. The
  // record's own externalId + object slug are in hand at the write — no
  // linked_object bridge lookup is needed (the old `writeResource` path, which
  // attached to an already-bridged record, was removed in R4). The retained
  // upload primitive is `client.uploadFile`; the FileRef → bytes step is
  // `fileRefToBlob`.

  // ── Event subscriptions (the listen-reconciliation seam) ────────────────
  // One Attio webhook serves every listen on a connection's `Changes`: it
  // takes every record event, and the host judges each arrival by the record
  // type it landed on. Attio issues the webhook's secret when it is made.

  async ensureEventSubscription(input: EnsureEdgeSubscriptionInput): Promise<EventSubscriptionRegistration | undefined> {
    if (input.edge !== ATTIO_CHANGES_EDGE) throw new Error(`attio: '${input.edge}' is not a listenable edge (only '${ATTIO_CHANGES_EDGE}')`);
    // The one webhook for this URL is held: it already takes every record event.
    if (input.current?.externalId !== undefined) return undefined;
    const client = await this.getApiClient();
    // Attio requires every subscription to carry a `filter` (nullable, but the
    // field must be present) — omitting it is a 400 `validation_type` on
    // `subscriptions[].filter`. `null` = every record of the event.
    const created = await client.createWebhook({
      targetUrl: input.callbackUrl,
      subscriptions: ATTIO_RECORD_EVENTS.map((event_type) => ({ event_type, filter: null })),
    });
    return { externalId: created.webhookId, secret: created.secret };
  }

  async removeEventSubscription(input: RemoveEdgeSubscriptionInput): Promise<void> {
    if (input.externalId === undefined) return;
    const client = await this.getApiClient();
    await client.deleteWebhook(input.externalId);
  }

  // ── Adapter-specific extensions (not part of the framework Adapter contract)
  //    — surface Attio's list catalog for the snapshot scope picker UI.

  async listLists(): Promise<{ id: string; name: string }[]> {
    const client = await this.getApiClient();
    return client.listLists();
  }

  // ── Internal: lazy API client construction ──────────────────────────────

  private async getApiClient(): Promise<AttioApiClient> {
    if (this.apiClient) return this.apiClient;
    this.apiClient = await this.host.client();
    return this.apiClient;
  }

}

/**
 * Flatten Attio's `record.values` envelope into scalar `{name, title, …}`
 * fields. The UI prettifier and `linked_object.data` consumers all want
 * scalars; Attio returns arrays of typed value objects. Mirrors
 * `buildRecordData` in services/knowledge_pipeline/output_v3/adapters/attio.ts.
 */
export function flattenAttioRecordValues(
  data: Record<string, unknown>,
): Record<string, unknown> {
  const flat: Record<string, unknown> = {};
  for (const [key, val] of Object.entries(data)) {
    if (!Array.isArray(val) || val.length === 0) {
      if (val !== null && typeof val !== 'object') flat[key] = val;
      continue;
    }
    const first = val[0] as Record<string, unknown>;
    if (typeof first !== 'object' || first === null) continue;
    const displayValue =
      first.value ??
      first.full_name ??
      first.first_name ??
      first.domain ??
      first.email_address ??
      first.original_email_address ??
      // status / select: surface the chosen option's title (see
      // extractAttioValue — same wire shape on the read path).
      optionTitle(first.status) ??
      optionTitle(first.option);
    if (displayValue != null && typeof displayValue !== 'object') {
      flat[key] = displayValue;
    }
  }
  return flat;
}

// ── Helpers ────────────────────────────────────────────────────────────────

/**
 * Read the post-translateFilter native shape passed to `snapshot()`. The
 * framework guarantees this came from this adapter's `translateFilter`, so
 * the shape is internal — but we still defensively default to `all` if
 * something unexpected slipped through.
 */
function parseNativeFilter(filter: unknown): AttioNativeFilter {
  if (filter === undefined || filter === null) return { kind: 'all' };
  if (typeof filter === 'object' && filter !== null && 'kind' in filter) {
    const f = filter as { kind: string; listId?: string };
    if (f.kind === 'all') return { kind: 'all' };
    if (f.kind === 'list' && typeof f.listId === 'string') {
      return { kind: 'list', listId: f.listId };
    }
    if (
      f.kind === 'records' &&
      'filter' in f &&
      typeof (f as { filter: unknown }).filter === 'object' &&
      (f as { filter: unknown }).filter !== null
    ) {
      return { kind: 'records', filter: (f as { filter: Record<string, unknown> }).filter };
    }
  }
  logger.warn('[AttioAdapter.snapshot] unexpected native filter shape; defaulting to all', {
    filter,
  });
  return { kind: 'all' };
}

// ── Capability declarations (chunk 4: adapter-capability-contract) ──────────
//
// What the movement language may ask of Attio, answered live from `describe()`.
// Split across the property grain (`attioFieldCapability`) and the edge grain
// (the two `EdgeCapability` constants):
//
//   • A collection off the adapter root (`crm-[c:companies]->`) is an UNBOUNDED
//     fan-out — Attio narrows it natively via its records-query API, so the
//     offerable fields are the target's per-property capability.
//   • A record-reference traversal (`company-[:associated_people]->`) yields a
//     BOUNDED set — the adapter runs the shared filter unit over it, so any
//     target field is filterable / orderable.
//
// ORDER is `bounded` on both, because `getRelated` reads no `orderBy` at all:
// the snapshot query carries the filter and nothing else, and the engine sorts
// what comes back. Saying `native` claimed a server-side sort that does not
// happen — and, now that the root capability is read rather than fabricated,
// would have narrowed every root ORDER BY to the fields Attio marks orderable
// while still sorting in the engine. The declaration follows the code
// (D2 — a declaration `getRelated` does not honour is a lie to correct here).
//
// Resource / Note / Task / Comment edges leave capability absent (unknown ⇒
// silent best-effort) until we model their bounds honestly.
const ATTIO_NATIVE_EDGE_CAP: EdgeCapability = {
  filter: 'native',
  order: 'bounded',
  supportsLimit: true,
};
const ATTIO_BOUNDED_EDGE_CAP: EdgeCapability = {
  filter: 'bounded',
  order: 'bounded',
  supportsLimit: true,
};

/**
 * The per-property half of the contract, by field kind — Attio's records-query
 * filter surface. Date fields add WITHIN (recency, which the adapter lowers to a
 * created/updated range). `json` / `file` / `reference` attributes aren't
 * server-side filterable (absent ⇒ not filterable natively; still filterable
 * across a bounded edge via the shared unit). Multi-valued and complex kinds
 * aren't orderable.
 */
function attioFieldCapability(kind: SchemaFieldKind, isMulti: boolean): FieldCapability | undefined {
  // A field holding several values answers `contains` (is this value among
  // them), which the module pushes as `$eq`. On a text attribute `contains` is
  // declared but is a substring test the engine runs: the declaration is what
  // lets a program write `Text.includes(...)` over a native edge.
  const holds = isMulti ? (['contains'] as const) : ([] as const);
  switch (kind) {
    case 'string':
      return { filterOperators: ['eq', 'neq', 'in', 'contains'], orderable: !isMulti };
    case 'number':
      return { filterOperators: ['eq', 'neq', 'in', 'gt', 'gte', 'lt', 'lte', ...holds], orderable: !isMulti };
    case 'date':
      return { filterOperators: ['eq', 'neq', 'gt', 'gte', 'lt', 'lte', 'within'], orderable: true };
    case 'enum':
      return { filterOperators: ['eq', 'neq', 'in', ...holds], orderable: !isMulti };
    case 'boolean':
      return { filterOperators: ['eq', 'neq'], orderable: false };
    default:
      return undefined;
  }
}

/**
 * The single object a record-reference attribute lands on, or `undefined` when
 * there isn't one — in which case the attribute publishes NO edge, and the
 * reason is logged (never dropped in silence).
 *
 * Attio names a record-reference's target two different ways, and only one of
 * them was ever read:
 *
 *   - `relationship` — the paired back-reference Attio mints for its OWN
 *     built-in links (a person's `parent_object`). Authoritative when present.
 *   - `config.record_reference.allowed_object_ids` — what a reference created
 *     through the Attio UI carries. Such an attribute has `relationship: null`,
 *     so reading targets from `relationship` alone made EVERY UI-created
 *     reference invisible (reported: a custom "Funds" object's multi-value
 *     "GPs" → People attribute never appeared as an edge).
 *
 * ONE EDGE, MANY LANDING TYPES. A reference allowed on several objects is one
 * edge onto a UNION of them (`targetTypeIds`), which is what it actually is —
 * the projection turns it into a `polymorphic` edge over a union position type,
 * so a read narrows with `IS` and a linked write must name the member it
 * creates. Splitting it into one edge per target would be the dishonest
 * alternative: they would all share this attribute's slug as `fieldId` — the
 * identity `getRecordReferenceTargets` traverses on — so each would deliver the
 * OTHER types' records too. (The `recordBackEdges` idiom gets away with
 * one-edge-per-object because there the object name IS the fieldId, which lets
 * the runtime filter.)
 *
 * A member the workspace catalog cannot name is DROPPED with a warning rather
 * than emitted as a raw UUID (the same leak class as the retired `attio:<slug>`
 * codec). What is left decides the shape: several members ⇒ the union, exactly
 * one ⇒ an ordinary single-target edge, none ⇒ no edge at all.
 *
 * Absent / empty `allowed_object_ids` means UNRESTRICTED, and that is still a
 * loud skip: an unbounded target set is not a target list. The TS analogue is
 * `any`, not a union.
 */
function resolveRecordReferenceTargets(
  attr: AttioAttribute,
  fieldId: string,
  obj: { id: string; name: string },
  objectsById: Map<string, AttioObjectInfo>,
): AttioObjectInfo[] {
  // An unresolvable target leaks an internal id that matches no type and drifts
  // at traversal-time field resolution (the same leak class as the retired
  // attio:<slug> codec), so a missing target is the honest projection either way.
  const unnameable = (reason: string): AttioObjectInfo[] => {
    logger.warn(
      `[AttioAdapter] record-reference '${fieldId}' on '${obj.name}': ${reason}`,
      { objectId: obj.id, attributeId: attr.id, fieldId, allowedObjectIds: attr.allowedObjectIds },
    );
    return [];
  };

  if (attr.relationshipObjectId) {
    const linked = objectsById.get(attr.relationshipObjectId);
    return linked !== undefined
      ? [linked]
      : unnameable(
          `publishes no edge: its linked object ${attr.relationshipObjectId} is not in the workspace catalog`,
        );
  }

  const allowed = attr.allowedObjectIds ?? [];
  if (allowed.length === 0) {
    return unnameable(
      'publishes no edge: it names no allowed object (unrestricted references have no landing type)',
    );
  }
  const resolved: AttioObjectInfo[] = [];
  for (const objectId of allowed) {
    const target = objectsById.get(objectId);
    if (target === undefined) {
      unnameable(`drops allowed object ${objectId} — it is not in the workspace catalog`);
      continue;
    }
    if (!resolved.some((r) => r.name === target.name)) resolved.push(target);
  }
  return resolved;
}

/**
 * Build a SchemaTypeDescriptor for one Attio object type. Lists attributes,
 * partitions reference attributes from value attributes, maps each to the
 * framework's field/reference shape.
 *
 * `objectsById` is the workspace's object catalog; a record-reference's target
 * is named by the linked object's display name (the framework identity, matching
 * how entry points are keyed), resolved by `resolveRecordReferenceTarget`.
 */
async function buildTypeDescriptor(
  client: AttioApiClient,
  obj: AttioObjectInfo,
  objectsById: Map<string, AttioObjectInfo>,
  ttlMs: number,
): Promise<SchemaTypeDescriptor> {
  const attrs = await withAttributeOptions(
    client,
    { objectId: obj.id },
    await client.listAttributes({ objectId: obj.id }),
    ttlMs,
  );

  const fields: SchemaFieldDescriptor[] = [];
  const references: SchemaReferenceDescriptor[] = [];

  for (const attr of attrs) {
    const fieldId = attr.apiSlug ?? attr.id;
    if (attr.type === 'record-reference') {
      const targetObjs = resolveRecordReferenceTargets(attr, fieldId, obj, objectsById);
      if (targetObjs.length === 0) {
        // No nameable landing type at all. SKIP — and never fall through to the
        // field branch: `mapAttributeTypeToFieldKind('record-reference')` yields
        // kind `reference`, which the movement projection discards silently, so
        // the attribute would become a phantom that is neither field nor edge
        // with nothing logged (the trap the actor-reference note below warns of).
        continue;
      }
      // The reference targets are named by the linked objects' display names —
      // the framework identity, matching how entry points are keyed. Several of
      // them is ONE edge onto their union; one is an ordinary edge, and says so
      // by declaring no target set at all.
      const targetTypeIds = targetObjs.map((t) => t.name);
      const targetTypeId = targetTypeIds[0];
      references.push({
        fieldId,
        ...(targetTypeIds.length > 1 ? { targetTypeIds } : {}),
        // The edge's NATURAL name is the attribute's own title ("Company"),
        // exactly as a field's is (`displayName: attr.name`). Attio's api slug
        // (`parent_object`) stays the `fieldId` — the stable identity the read
        // path and `backingFields` key on — but it is Attio's internal
        // vocabulary and must never be what an author types. These edges are
        // writable, so the slug would otherwise land verbatim in movement
        // source (`write person-[:parent_object]-> { … }`).
        //
        // Titles are unique only by convention (Attio enforces uniqueness on
        // `api_slug`, not `title`), which is the SAME risk fields already
        // carry — references adopting the convention removes an
        // inconsistency rather than adding a class of risk.
        name: attr.name,
        targetTypeId,
        cardinality: attr.isMulti ? 'many' : 'one',
        // A record-reference traversal yields a bounded set — the adapter runs
        // the shared filter unit over it (chunk 4).
        capability: ATTIO_BOUNDED_EDGE_CAP,
        // The attribute-list API surfaces `is_required` on every
        // attribute, record-references included — a required reference
        // attribute IS a required edge (the movement projection rule).
        ...(attr.isRequired === true ? { required: true } : {}),
        // Attio record-references are backed by the attribute itself —
        // when the attribute changes, the edge changes. Lets event-mode
        // prune traversal when a webhook tells us the FK didn't move.
        //
        // Includes both the API slug (preferred fieldId) and the UUID
        // (`attr.id`) because Attio webhooks surface changes as attribute
        // UUIDs in `id.attribute_id`, while authored TGs typically
        // reference attributes by slug. Containing both shapes lets the
        // runtime match regardless of which form the change-info carries.
        backingFields: attr.id && attr.id !== fieldId ? [fieldId, attr.id] : [fieldId],
        // A record-reference IS a linked write (layer 13 makes the promise
        // explicit). `classifyParentLink` exists precisely to serve this edge:
        // it matches the write's `edgeName` against the record-reference
        // attributes of BOTH endpoints — Attio reference attributes are
        // single-directional, so the attribute backing `Person -[:company]->
        // Company` may live on either side — and then either folds the value
        // into the child's own create/update payload (`child-ref`) or PATCHes
        // it onto the parent afterwards (`parent-ref` → `linkParentReference`,
        // which read-modify-writes a multi attribute so existing links
        // survive). Both `createRecord` and `updateRecord` run that loop, so a
        // matched child links exactly like a new one.
        //
        // Gated on the attribute's own writability: Attio marks derived
        // reverse-relationship attributes `is_writable: false`, and a PATCH to
        // one is rejected — an unwritable attribute is an honestly read-only
        // edge.
        ...(attr.isWritable !== false ? { writable: true } : {}),
      });
      continue;
    }

    const kind = mapAttributeTypeToFieldKind(attr.type);
    fields.push({
      fieldId,
      displayName: attr.name,
      kind,
      enumValues:
        attr.type === 'select' || attr.type === 'status'
          ? attr.options?.map((o) => o.name)
          : undefined,
      writable: attr.isWritable ?? true,
      required: attr.isRequired ?? false,
      cardinality: attr.isMulti ? 'many' : 'one',
      capability: attioFieldCapability(kind, attr.isMulti ?? false),
    });
  }

  // Append the system record metadata (`Created At`) the object-attributes
  // API doesn't reliably return — a read-only date the engine can use as a
  // `within` recency key. Skip any whose slug a custom attribute already
  // claimed so the object's own attributes always win.
  const customSlugs = new Set(fields.map((f) => f.fieldId));
  for (const sys of ATTIO_RECORD_SYSTEM_DATE_FIELDS) {
    if (!customSlugs.has(sys.fieldId)) fields.push(sys);
  }

  return {
    // The framework identity for the type IS its display name; the structured
    // slug/UUID lives only in the adapter's private name cache.
    typeId: obj.name,
    displayName: obj.name,
    // The webhook event payload's `id.object_id` is the object's UUID;
    // surfacing it here lets the editor build enum completions keyed by
    // UUID (so the runtime equality matches) while displaying the
    // object's plural noun as the option label.
    externalId: obj.id,
    fields,
    references,
    // An object's records are removed by `deleteRecord` (Attio's DELETE
    // endpoint); its list entries, notes, tasks and files are not.
    deletable: true,
    uniquenessConstraints: uniquenessConstraintsFromAttrs(attrs),
    // Attio resolves a fuzzy uniqueness component via its `$contains`
    // filter (see buildPropertyMatch), so FUZZY is allowed on Attio writes.
    supportsFuzzyResolution: true,
  };
}

/**
 * Translate Attio's per-attribute `is_unique` flag into engine-shaped
 * uniqueness constraints. Each unique attribute becomes its own
 * OR-branch (a one-entry constraint), so authors see "unique by email
 * OR unique by domain" rather than "unique by email AND domain".
 */
function uniquenessConstraintsFromAttrs(
  attrs: AttioAttribute[],
): UniquenessConstraints {
  const any: UniquenessConstraints['any'] = [];
  for (const attr of attrs) {
    if (!attr.isUnique) continue;
    const fieldId = attr.apiSlug ?? attr.id;
    any.push({ all: [{ field: fieldId }] });
  }
  return { any };
}

/**
 * Build a per-list synthetic type. The list's entry attributes become
 * the type's fields — so traversing `Companies → -[:Hot Leads]->` lands
 * on a position whose fields are exactly the columns the user can set
 * on a Hot Leads entry (Stage, Owner, Last Touched, …). Reference
 * attributes are skipped — entries CAN have record-reference attrs but
 * we don't yet model traversing them. Display name is the list's name.
 */
function buildPerListTypeDescriptor(
  list: AttioListInfo,
  attrs: AttioAttribute[],
  objects: AttioObjectInfo[],
): SchemaTypeDescriptor {
  const fields: SchemaFieldDescriptor[] = [];
  for (const attr of attrs) {
    if (attr.type === 'record-reference') continue;
    const fieldId = attr.apiSlug ?? attr.id;
    const kind = mapAttributeTypeToFieldKind(attr.type);
    fields.push({
      fieldId,
      displayName: attr.name,
      kind,
      enumValues:
        attr.type === 'select' || attr.type === 'status'
          ? attr.options?.map((o) => o.name)
          : undefined,
      writable: attr.isWritable ?? true,
      required: attr.isRequired ?? false,
      cardinality: attr.isMulti ? 'many' : 'one',
      capability: attioFieldCapability(kind, attr.isMulti ?? false),
    });
  }
  // Append the system entry metadata fields (`Added to list at`) that the
  // list-attributes API never returns — a read-only date the engine can
  // use as a `within` recency key. Skip any whose slug a custom attribute
  // already claimed so the list's own attributes always win.
  const customSlugs = new Set(fields.map((f) => f.fieldId));
  for (const sys of ATTIO_ENTRY_SYSTEM_DATE_FIELDS) {
    if (!customSlugs.has(sys.fieldId)) fields.push(sys);
  }
  return {
    // The list's display name IS its framework identity (the list id lives in
    // the private name cache).
    typeId: list.name,
    displayName: list.name,
    fields,
    // The up-hop to the parent record this list attaches to — scoped to the
    // list's own parent object(s), so a per-list entry resolves straight to
    // its typed record — PLUS the universal attachable reads (Notes/Tasks/
    // Comments) every entry can carry. A per-list type is now the landing for a
    // list-entry event (the webhook event's per-list edge), so it must offer
    // the same reads the retired generic `List Entry` did — its single scoped
    // parent instead of the generic's three.
    references: [...ATTACHABLE_READS_FROM_ENTRIES, ...recordBackEdges(objects, list.parentObjectSlugs)],
    uniquenessConstraints: uniquenessConstraintsFromAttrs(attrs),
    // Attio resolves a fuzzy uniqueness component via its `$contains`
    // filter (see buildPropertyMatch), so FUZZY is allowed on Attio writes.
    supportsFuzzyResolution: true,
  };
}

function mapAttributeTypeToFieldKind(type: string): SchemaFieldKind {
  switch (type) {
    case 'number':
    case 'currency':
    case 'rating':
      return 'number';
    case 'checkbox':
      return 'boolean';
    case 'date':
    case 'timestamp':
      return 'date';
    case 'select':
    case 'status':
      return 'enum';
    case 'record-reference':
      return 'reference';
    // Actor-references (Attio "User" fields — Deal owner, Created by, …) are
    // SETTABLE values: you assign a workspace member by email, not an edge to a
    // traversable record. Surface them as a writable string field (the author
    // writes an email — a literal or a claim a host function answers — and createRecord/updateRecord resolves it to the workspace
    // member). Mapping them to 'reference' made them phantom edges that
    // buildTypeDescriptor never added to `references` and schema_projection then
    // silently dropped, so required User fields vanished from write completions.
    case 'actor-reference':
      return 'string';
    case 'location':
    case 'interaction':
      return 'json';
    // Attio's attribute-type enum (`interface.ts`) doesn't currently
    // enumerate a file kind, but the raw Attio API surface uses the
    // string `'file'` for attachment attributes (see also the
    // best-effort detection in `parseAttioFileEntry`). When it does
    // surface, route it to the typed file primitive so the editor
    // routes File-typed expressions only into File-typed targets
    // (E5, wave-2).
    case 'file':
      return 'file';
    case 'text':
    case 'email-address':
    case 'phone-number':
    case 'domain':
    case 'personal-name':
    default:
      return 'string';
  }
}

/**
 * Attio stores values as arrays of typed objects. Pull a sensible scalar from
 * the first entry — `value` for plain types, named fields for personal-name /
 * email / domain. Returns the raw array if no scalar is extractable so callers
 * can decide.
 */
/**
 * Translate a list of (propTypeId, scalar value, fuzzy) entries into an
 * Attio filter body. Typed attributes (domain, email, phone, reference)
 * carry a sub-attribute wrapper that Attio's filter API requires —
 * `{ domains: { domain: { $eq: "x.com" } } }` rather than
 * `{ domains: { $eq: "x.com" } }`. Without this the API returns 400
 * `filter_error`.
 *
 * Caller is responsible for cartesian-expanding array-valued entries
 * upstream so every value here is a scalar.
 */
/** The top-level AND-ed conjuncts of a predicate (a bare predicate is one
 *  conjunct). Nested ANDs flatten; OR / other shapes stay whole. */
function flattenAndConjuncts(expr: Expression): Expression[] {
  if (expr.type === 'logical' && expr.op === 'and') {
    return expr.operands.flatMap(flattenAndConjuncts);
  }
  return [expr];
}

/** An attribute whose membership test Attio's `$eq` answers. A record
 *  reference is an edge, never a field a WHERE names, so it is not one. */
function holdsSeveralValues(attr: { type: string; isMulti: boolean } | undefined): boolean {
  return attr?.isMulti === true && attr.type !== 'record-reference';
}

/** A literal Attio's `$eq` can test membership of. An empty or null literal
 *  stays with the engine: Attio reads `{$eq: null}` / `{$eq: ""}` as "has no
 *  value", which is not what membership of an empty value means. */
function isPushableMember(value: unknown): boolean {
  return !Array.isArray(value) && value !== null && value !== undefined && value !== '';
}

/** The attribute and literal a WHERE conjunct pushes as Attio's `$eq`:
 *  `field == value`, and for a multiselect field `field contains value` (what
 *  `List.includes(field, value)` sends) and `value IN field` (older cores send
 *  it): Attio's `$eq` on a multiselect matches a record that holds the value, so
 *  the three spellings send one request. `contains` on a field that holds one
 *  value is a substring test Attio's `$eq` cannot answer, so it stays with the
 *  engine. `undefined` when the conjunct is none of these. */
function pushableEquality(
  conjunct: Expression,
  slugForField: Map<string, string>,
  attrBySlug: Map<string, { type: string; isMulti: boolean }>,
): { slug: string; value: unknown } | undefined {
  if (conjunct.type !== 'compare') return undefined;
  const isField = (e: Expression) => e.type === 'property' || e.type === 'edge_property';
  const slugOf = (e: Expression) => (isField(e) && 'propertyTypeId' in e ? slugForField.get(naturalName(e.propertyTypeId)) : undefined);
  if (conjunct.op === 'eq' && conjunct.right.type === 'static') {
    const slug = slugOf(conjunct.left);
    return slug === undefined ? undefined : { slug, value: conjunct.right.value };
  }
  if (conjunct.op === 'in' && conjunct.left.type === 'static') {
    const slug = slugOf(conjunct.right);
    return slug !== undefined && holdsSeveralValues(attrBySlug.get(slug)) && isPushableMember(conjunct.left.value)
      ? { slug, value: conjunct.left.value }
      : undefined;
  }
  if (conjunct.op === 'contains' && conjunct.right.type === 'static') {
    const slug = slugOf(conjunct.left);
    return slug !== undefined && holdsSeveralValues(attrBySlug.get(slug)) && isPushableMember(conjunct.right.value)
      ? { slug, value: conjunct.right.value }
      : undefined;
  }
  return undefined;
}

function buildAttioBranchFilter(
  entries: { propTypeId: string; value: unknown; fuzzy: boolean }[],
  attrBySlug: Map<string, { type: string }>,
  within: { dateFieldSlug: string; cutoffIso: string }[] = [],
): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const { propTypeId, value, fuzzy } of entries) {
    out[propTypeId] = buildAttioPredicate(attrBySlug.get(propTypeId)?.type, value, fuzzy);
  }
  // Temporal scopes: emit a `$gte` filter on each date field. If the
  // same field already appears as a scalar entry in this branch (rare),
  // the within clause replaces it — recency wins because it's the more
  // specific predicate.
  for (const w of within) {
    out[w.dateFieldSlug] = { $gte: w.cutoffIso };
  }
  return out;
}

function buildAttioPredicate(
  attrType: string | undefined,
  value: unknown,
  fuzzy: boolean,
): unknown {
  const op = fuzzy ? '$contains' : '$eq';
  const v = fuzzy ? String(value) : value;
  switch (attrType) {
    case 'domain':
      return { domain: { [op]: v } };
    case 'email-address':
      return { email_address: { [op]: v } };
    case 'phone-number':
      // Phone $contains is brittle (raw vs. formatted); fall back to $eq.
      return { phone_number: { $eq: v } };
    case 'record-reference':
    case 'actor-reference':
      return { target_record_id: { $eq: v } };
    default:
      return { [op]: v };
  }
}

/**
 * Walk a dot-separated path through a nested object. Returns null at any
 * missing segment or when the source isn't an object. Used to read fields
 * on the webhook event payload (`id.object_id`, `id.record_id`, ...) — the
 * field naming convention encodes the nesting as a flat string so authors
 * write `event.id.object_id` instead of nested traversal.
 */
function readDotPath(data: unknown, path: string): unknown {
  if (data === null || data === undefined) return null;
  const parts = path.split('.');
  let cursor: unknown = data;
  for (const part of parts) {
    if (cursor === null || cursor === undefined) return null;
    if (typeof cursor !== 'object') return null;
    cursor = (cursor as Record<string, unknown>)[part];
  }
  return cursor ?? null;
}

/**
 * Parsed Attio file record carried on an `attio:file` position's `data`.
 * Keyed by the `attio:file` descriptor's field ids (`describeFileMeta`), so
 * `getFieldValue` reads each field straight off it.
 */
interface AttioFileRecord {
  id: string;
  name: string | null;
  contentType: string | null;
  url: string | null;
}

/**
 * Best-effort detection of a file-shaped value entry inside an Attio
 * `record.values[slot]` array. Attio's file values look like
 * `{ file_id, file_url?, name, content_type }` (sometimes nested under
 * `file: {...}` or `value: {...}` depending on attribute kind). The
 * attribute-type catalogue in `interface.ts` doesn't enumerate `file`
 * today, so we detect by value shape rather than by attribute type.
 * Returns null when the entry isn't a file.
 */
function parseAttioFileEntry(
  entry: unknown,
):
  | {
      fileId: string;
      url: string | null;
      name: string | null;
      contentType: string | null;
    }
  | null {
  if (!entry || typeof entry !== 'object') return null;
  const e = entry as Record<string, unknown>;
  // The file fields may live at the top level of the value entry, or
  // nested under `value` / `file`. Try each in turn.
  const candidates: Record<string, unknown>[] = [e];
  if (e.value && typeof e.value === 'object') candidates.push(e.value as Record<string, unknown>);
  if (e.file && typeof e.file === 'object') candidates.push(e.file as Record<string, unknown>);
  for (const c of candidates) {
    const fileId = c.file_id ?? c.fileId;
    if (typeof fileId !== 'string' || fileId.length === 0) continue;
    const url = pickStringField(c, ['file_url', 'url', 'document_url']);
    const name = pickStringField(c, ['name', 'file_name', 'filename']);
    const contentType = pickStringField(c, ['content_type', 'contentType', 'mime_type', 'mimeType']);
    return { fileId, url, name, contentType };
  }
  return null;
}

function pickStringField(
  obj: Record<string, unknown>,
  keys: string[],
): string | null {
  for (const k of keys) {
    const v = obj[k];
    if (typeof v === 'string' && v.length > 0) return v;
  }
  return null;
}

/**
 * Split a write's `fields` into the file values to upload and the rest to
 * pass through to Attio's record values envelope.
 *
 * A `file`-kind field's value is a file the engine holds, redeemed for its
 * bytes on this side. Multi-cardinality file attributes arrive as an array of
 * them. Detection is by the engine's own mark (`isFileValue`), never the
 * value's keys: Attio's attribute catalogue doesn't enumerate a file kind, and
 * a dict that spells a descriptor is data the author wrote, not a file.
 *
 * The file fields are dropped from the passthrough payload because Attio has
 * no per-attribute file write — files attach to the record as a whole via
 * `/v2/files/upload` (`uploadFileRefs`), and a raw `FileRef` in the values
 * envelope would be rejected by the records API.
 */
/**
 * How a record→record `parentLink` resolves: the reference attribute lives
 * on the child (set during its own write) or on the parent (linked after).
 */
type ParentLinkClassification =
  | {
      kind: 'child-ref';
      fieldSlug: string;
      value: Array<{ target_object: string; target_record_id: string }>;
    }
  | {
      kind: 'parent-ref';
      parentObjectId: string;
      parentRecordId: string;
      fieldSlug: string;
      isMulti: boolean;
      childObjectSlug: string;
    };

/**
 * Pull `{ target_object, target_record_id }` out of an Attio record-reference
 * value (read back as an array of target objects). Used to union a child into
 * a parent's multi-value reference without clobbering existing links.
 */
function extractReferenceTargets(
  raw: unknown,
): Array<{ target_object: string; target_record_id: string }> {
  if (!Array.isArray(raw)) return [];
  const out: Array<{ target_object: string; target_record_id: string }> = [];
  for (const item of raw) {
    if (item && typeof item === 'object') {
      const t = item as { target_object?: unknown; target_record_id?: unknown };
      if (typeof t.target_object === 'string' && typeof t.target_record_id === 'string') {
        out.push({ target_object: t.target_object, target_record_id: t.target_record_id });
      }
    }
  }
  return out;
}

function partitionFileFields(fields: Record<string, unknown>): {
  recordFields: Record<string, unknown>;
  fileRefs: FileRef[];
} {
  const recordFields: Record<string, unknown> = {};
  const fileRefs: FileRef[] = [];
  for (const [key, value] of Object.entries(fields)) {
    // Attio rejects `null` outright (`validation_type` / "Invalid input") —
    // it expects a value or omission, not null. The engine writes null for a
    // field that evaluated to nothing, so omit those here rather than POST a
    // value Attio bounces. Mirrors the v3 output adapter (adapters/attio/
    // output.ts), which skips null/undefined before building the payload.
    // To CLEAR an existing value, a mapping must produce an empty array (`[]`),
    // Attio's documented "unset" — which is preserved here.
    if (value === null || value === undefined) {
      continue;
    }
    if (isFileValue(value)) {
      fileRefs.push(value);
      continue;
    }
    if (Array.isArray(value) && value.length > 0 && value.every(isFileValue)) {
      fileRefs.push(...value);
      continue;
    }
    recordFields[key] = value;
  }
  return { recordFields, fileRefs };
}

/**
 * A `FileRef` as `client.uploadFile` takes it: its bytes as a stream the host
 * opens again for each attempt, and the length the upload declares first (Attio
 * takes a file as one multipart part, so the form's length is known before a
 * byte is sent). A file with no length cannot be declared, so it is refused
 * before anything is sent. A file the host could not read fails the write, as
 * an unreadable file should, rather than being dropped.
 */
function fileUploadOf({ ref, host, operation }: { ref: FileRef; host: Pick<AttioHost, 'files'>; operation: FileWriteOperation }): { file: AttioUploadFile; fileName: string } {
  const { size } = ref;
  if (size === undefined || !Number.isSafeInteger(size) || size < 0) {
    throw new WriteNotAppliedError(
      `AttioAdapter.${operation}: file value "${ref.name ?? 'unnamed'}" carries no length, and Attio takes a file in one request that declares its length. ` +
        `A file made from a web address has no length and cannot be attached: pass a file that came from a module or was stored instead.`,
    );
  }
  const tooLarge = attioFileTooLarge({ fileName: ref.name ?? 'attachment', length: size });
  if (tooLarge !== undefined) throw new WriteNotAppliedError(`AttioAdapter.${operation}: ${tooLarge.message}`);
  return {
    file: { source: () => host.files.read(ref), length: size, contentType: ref.contentType ?? 'application/octet-stream' },
    fileName: ref.name ?? 'attachment',
  };
}

/** Which write a file value came with, for the text a refusal carries. */
type FileWriteOperation = 'createRecord' | 'updateRecord';

/** What the adapter is built over: the client for the install's credential,
 *  and the host's tenant, files and fetch. */
export interface AttioHost {
  /** The tenant the install belongs to; the catalog caches by it. */
  tenant: string;
  /** The client for the install's credential, asked for on first use. */
  client(): Promise<AttioApiClient>;
  /** The bytes of a file a write carries, opened as a stream. */
  files: Pick<ModuleFileStreams, 'read'>;
  /** The most records a search for a match may find before the write refuses; read at each use. */
  judgeCandidates?(): number;
  /** How long, in seconds, the objects, lists, attributes and options read from Attio are kept; read at each use. */
  schemaCacheSeconds?(): number;
}

/** The rest of a write call after its first request was applied. A failure
 *  there may not say "not applied" (a spent 429, a refused credential): the
 *  first request changed Attio, and running the write again would repeat it. */
async function afterTheWrite(done: string, rest: () => Promise<void>): Promise<void> {
  try {
    await rest();
  } catch (error) {
    throw mayHaveApplied(done, error);
  }
}

/** A write call whose first request was a read: a failure says what it said
 *  until the call's first write was applied, and "may have applied" after. */
async function fromTheFirstWrite(done: string, writes: (wrote: () => void) => Promise<void>): Promise<void> {
  let applied = false;
  try {
    await writes(() => {
      applied = true;
    });
  } catch (error) {
    if (!applied) throw error;
    throw mayHaveApplied(done, error);
  }
}

/** A write's search for a record that already fits its unique by did not
 *  answer: nothing was written, and the write fails rather than create. */
function matchSearchFailed(input: { recordType: string; why: string; cause: unknown }): WriteNotAppliedError {
  const said = input.cause instanceof Error ? input.cause.message : String(input.cause);
  const status = /Attio Error: (\d{3})/.exec(said)?.[1];
  return new WriteNotAppliedError(
    `AttioAdapter: the search for a ${input.recordType} record that already fits the written unique by fields ${input.why}. Nothing was written. Attio said: ${said}`,
    { cause: input.cause, ...(status !== undefined ? { status: Number(status) } : {}) },
  );
}

function mayHaveApplied(done: string, error: unknown): WriteMayHaveAppliedError {
  const message = error instanceof Error ? error.message : String(error);
  return new WriteMayHaveAppliedError(`Attio ${done}, then failed: ${message}`, { cause: error });
}
