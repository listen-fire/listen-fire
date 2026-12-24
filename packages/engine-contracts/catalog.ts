// Translation Graph — typed contract for the unified data-translation primitive.
// New translation graphs are stored as JSONB conforming to this schema; existing
// structures (output v3 trees, extraction graphs) are projected into this contract
// via read-only adapters (P12).

import { z } from 'zod';
import type { DeclaredEffectRow, KeyBecomes, LanguageVersion, SchemaFieldType, SettingsBecome } from 'movement-lang';

import type { UniquenessConstraints } from './uniqueness';
import type { EphemeralOriginRef, Position, PositionIdentity, SourcePosition } from './position';
import type { FieldEvidence, Resource } from './records';
import type { FilterExpression, TraversalStep } from './expression/schemas';
import type { Expression } from './expression/expression';
import type { EdgeCapability, EdgeSequencing, FieldCapability } from 'movement-lang/expression/types';

import { uniquenessConstraintsSchema } from './uniqueness';
import { canonicalJson } from './conformance/recording';
import {
  expressionSchema,
  filterExpressionSchema,
  traversalStepSchema,
} from './expression/schemas';


// The `translation_graph` / `schema_type` tables were dropped (kill-tg phase
// 6), so their kysely id brands are gone. These TG-body schemas are vestigial
// (no live storage consumer), but kept compiling; brand the ids locally.
type TranslationGraphId = string & { readonly __brand: 'TranslationGraphId' };

// ── ExpressionType: value-type primitives used in generic shapes ───────────
// The expression type system describes the static type of a value flowing
// through an expression. Used by `GenericShape.properties` to declare the
// shape of an in-memory value produced by an input TG and consumed by a
// standalone TG (see `../../composition.md`).
//
// `File` is a first-class primitive — a typed binary handle. See
// `../../resources_currency.md` for its semantics.
//
// File primitive
//
// This deliberately extends but does not subsume `schemaFieldKindSchema`
// below. SchemaFieldKind is the adapter-descriptor's runtime-field type
// (already in production); ExpressionType is the broader expression-system
// type that adds composability (lists, nested records, File). Adapter field
// kinds project into ExpressionType — every SchemaFieldKind has an
// ExpressionType equivalent.

/** The names a record's `optional` lists that are not among its `fields`. */
export function unknownOptionalNames(record: { fields: Record<string, unknown>; optional?: string[] }): string[] {
  return (record.optional ?? []).filter((name) => !Object.hasOwn(record.fields, name));
}

export const expressionTypeSchema: z.ZodType<ExpressionType> = z.lazy(() =>
  z.discriminatedUnion('kind', [
    z.object({ kind: z.literal('string') }),
    z.object({ kind: z.literal('number') }),
    z.object({ kind: z.literal('boolean') }),
    z.object({ kind: z.literal('date') }),
    z.object({ kind: z.literal('timestamp') }),
    z.object({ kind: z.literal('json') }),
    z.object({
      kind: z.literal('enum'),
      values: z.array(z.string()),
    }),
    /** File — typed binary handle. Carries content-type + optional name.
     *  Flows through expressions, transforms, and `#extract`'s `data:`
     *  config. */
    z.object({ kind: z.literal('file') }),
    /** List of T. Inhabits `properties` for multi-valued fields and `edges`
     *  for many-cardinality edges (the edge target is List<recordShape>). */
    z.object({
      kind: z.literal('list'),
      element: expressionTypeSchema,
    }),
    /** Inline record shape — used to describe the destination of an edge
     *  in a `GenericShape`. */
    z
      .object({
        kind: z.literal('record'),
        fields: z.record(z.string(), expressionTypeSchema),
        /** Member names a value may leave out. A plugin's record input says
         *  which of its members a call may omit. */
        optional: z.array(z.string()).optional(),
      })
      .superRefine((record, ctx) => {
        for (const name of unknownOptionalNames(record)) {
          ctx.addIssue({ code: 'custom', message: `record.optional names '${name}', which is not one of the record's fields` });
        }
      }),
    /** `string & Brand<"claim:email/address">`: `of` narrowed by each brand. A
     *  plugin parameter declares one; only a string or a number takes a brand. */
    z.object({
      kind: z.literal('branded'),
      of: expressionTypeSchema.refine((of) => of.kind === 'string' || of.kind === 'number', {
        error: 'branded.of: expected a string or a number',
      }),
      brands: z.array(z.string().min(1)).min(1),
    }),
    /** One of several types, as the catalog spells a union. */
    z.object({
      kind: z.literal('union'),
      of: z.array(expressionTypeSchema).min(1),
    }),
  ]),
);

export type ExpressionType =
  | { kind: 'string' }
  | { kind: 'number' }
  | { kind: 'boolean' }
  | { kind: 'date' }
  | { kind: 'timestamp' }
  | { kind: 'json' }
  | { kind: 'enum'; values: string[] }
  | { kind: 'file' }
  | { kind: 'list'; element: ExpressionType }
  | { kind: 'record'; fields: Record<string, ExpressionType>; optional?: string[] }
  | { kind: 'branded'; of: ExpressionType; brands: string[] }
  | { kind: 'union'; of: ExpressionType[] };

// ── GenericShape: declared in-memory contract for a TG side ─────────────────
// Used by `kind: 'generic'` schemaRefs. The shape declares properties (typed
// values) and edges (typed walks to record-shaped destinations). The
// destination of an edge is itself an ExpressionType — typically a `record`
// (single neighbour) or `list<record>` (many neighbours).

export const genericEdgeSchema = z.object({
  /** The destination type of the edge. A many-cardinality edge has
   *  `target: { kind: 'list', element: { kind: 'record', ... } }`; a
   *  single-cardinality edge has `target: { kind: 'record', ... }`. */
  target: expressionTypeSchema,
});

export type GenericEdge = z.infer<typeof genericEdgeSchema>;

export const genericShapeSchema = z.object({
  properties: z.record(z.string(), expressionTypeSchema),
  edges: z.record(z.string(), genericEdgeSchema),
});

export type GenericShape = z.infer<typeof genericShapeSchema>;

// ── SchemaRef: which adapter's schema interprets a side of the graph ───────
//
// `generic` and `generic_reference` extend the union to support
// materialise-then-chain composition: an input TG declares its target as
// `generic_reference` pointing at a standalone TG, whose `source` is
// `generic` with the matching shape. The runtime materialises the input
// TG's output as a concrete value of the declared shape and feeds it to
// the standalone TG. See `../../composition.md`.
//
// `generic_reference` only makes sense on the target side (a TG cannot
// "consume by reference"; consumption happens through a declared
// generic source). Zod-level enforcement: `tg_id` is required and typed
// as `TranslationGraphId` (the kysely brand on `knowledge.translation_graph.id`).
// Validation of the source/target side-restriction lives in the F3 saver
// (out of scope here — types just expose the union).

export const schemaRefSchema = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('knowledge-graph') }),
  z.object({
    kind: z.literal('adapter'),
    adapterType: z.string(),
    // N3-P adapter terminals additionally carry a `credentialsId` on
    // the same jsonb (the tight N3 zod `targetSchemaRefSchema` reads
    // adapter identity off `adapterType` directly — single source of
    // truth, no parallel `adapterKind` field). Optional so legacy
    // adapter refs (no credentialsId) still parse.
    credentialsId: z.string().nullable().optional(),
  }),
  z.object({ kind: z.literal('generic'), shape: genericShapeSchema }),
  z.object({
    kind: z.literal('generic_reference'),
    /** Id of the standalone TG whose `source.shape` this references. The
     *  branded type matches `knowledge.translation_graph.id` so call
     *  sites can pass it directly. Required — `generic_reference` with no
     *  target is meaningless. */
    // Brand is applied via the kysely-generated `TranslationGraphId` —
    // zod cannot carry the brand directly, so the schema validates the
    // raw string and the inferred type uses `unknown` as the input bridge.
    // Call sites pass the branded id; downstream uses receive the brand back.
    tg_id: z.string().min(1) as unknown as z.ZodType<TranslationGraphId>,
  }),
  // N3 dynamic source — the trigger's raw adapter feed; only valid on
  // a TG source. Stored alongside the legacy adapter/knowledge-graph
  // kinds so `parseRowBodyLenient` accepts N3-shaped provisioning bodies.
  z.object({
    kind: z.literal('dynamic'),
    adapterKind: z.string().min(1),
    // Optional object-type discriminant (D4). Names which variant of the
    // adapter's feed this edge TG consumes (e.g. Attio 'company' vs
    // 'person'); lets a root `branch` narrow the dynamic source per arm.
    objectType: z.string().min(1).optional(),
    credentialsId: z.string().nullable(),
  }),
  // N3 static — a named schema_type row, used for both source and
  // target of inner / intermediate TGs.
  z.object({
    kind: z.literal('static'),
    schemaTypeId: z.string().min(1),
  }),
  // Unset — a freshly-created action whose destination the author hasn't
  // chosen yet. Parses (so the row reads back) but is NOT a valid terminal:
  // the orchestration validator blocks going live until it's pointed
  // somewhere. Lets "Add action" avoid silently defaulting to the KG.
  z.object({ kind: z.literal('unset') }),
]);

export type SchemaRef = z.infer<typeof schemaRefSchema>;

/**
 * Resolve a `SchemaRef` to a concrete adapter type when one exists.
 *
 * - `knowledge-graph` → `'kg'` (the KG's adapter type)
 * - `adapter` → its `adapterType`
 * - `generic` / `generic_reference` → `null` (these refs don't dispatch
 *   through a concrete adapter; the runtime resolves them via the
 *   materialise-then-chain composition runtime, landing in wave-1 R6)
 *
 * Existing code that needs an adapter type should call this helper and
 * handle the `null` case explicitly (throw, fallback, etc.). This is the
 * single narrowing point for the schemaRef union so the F2-extension
 * arms (`generic`, `generic_reference`) don't silently fall through to
 * wrong behaviour.
 *
 *   ("F2 — Extending schemaRefSchema breaks .adapterType narrowing")
 */
const KG_ADAPTER_TYPE_FOR_REF = 'kg';

export function adapterTypeForRef(ref: SchemaRef): string | null {
  switch (ref.kind) {
    case 'knowledge-graph':
      return KG_ADAPTER_TYPE_FOR_REF;
    case 'adapter':
      return ref.adapterType;
    case 'generic':
    case 'generic_reference':
      return null;
    case 'dynamic':
      return ref.adapterKind;
    case 'static':
    case 'unset':
      return null;
  }
}

/**
 * Where the credential lives on a schemaRef. `adapter` and `dynamic`
 * refs carry their own `credentialsId` under the N3-P substrate (the
 * canonical post-N3-T location); the other arms never do. Centralised
 * so the schema-introspection endpoints resolve credentials from the
 * same place `resolveAdapter` (translation_agent.ts) reads them, rather
 * than the legacy single `pipeline_output.credentials_id` path.
 *
 * issue #4
 */
export function credentialsIdFromRef(ref: SchemaRef): string | null {
  switch (ref.kind) {
    case 'adapter':
      return ref.credentialsId ?? null;
    case 'dynamic':
      return ref.credentialsId ?? null;
    case 'knowledge-graph':
    case 'generic':
    case 'generic_reference':
    case 'static':
    case 'unset':
      return null;
  }
}

// ── ChangedFieldsPredicate: gate a mapping on the mutation's changed fields ─
// Per P15. Used by mappings on translation graphs fired from mutation triggers.
// For non-mutation triggers the predicate defaults to 'always'.

const changedFieldsPredicateSchema = z.discriminatedUnion('op', [
  z.object({ op: z.literal('any-of'), fields: z.array(z.string()) }),
  z.object({ op: z.literal('all-of'), fields: z.array(z.string()) }),
  z.object({ op: z.literal('none-of'), fields: z.array(z.string()) }),
  z.object({ op: z.literal('always') }),
]);

// ── FieldMapping: write-permission semantics + runWhen extension ───────────
// Diverges from the output v3 fieldMappingSchema by adding `semantics` (overwrite /
// set-if-null / merge per P7.1) and `runWhen` (per P15). When wrapping existing
// output v3 trees through the read adapter, semantics defaults to 'overwrite' and
// runWhen is omitted.

const fieldMappingSemanticsSchema = z.enum(['overwrite', 'set-if-null', 'merge']);
export type FieldMappingSemantics = z.infer<typeof fieldMappingSemanticsSchema>;

const tgFieldMappingSchema = z.object({
  targetField: z.string(),
  /**
   * Source-side expression that produces the value to write. Optional
   * so the editor can render a freshly-added field row with no
   * pre-seeded `static ""` placeholder — the row is "configured" only
   * once the author types something. The engine treats an absent
   * expression as "skip this mapping" (same as a mapping that
   * evaluates to undefined). Once authored, the expression is always
   * present.
   */
  expression: expressionSchema.optional(),
  semantics: fieldMappingSemanticsSchema.default('overwrite'),
  runWhen: changedFieldsPredicateSchema.optional(),
  dataType: z.enum(['string', 'number', 'boolean', 'json', 'documents']).optional(),
});

export type TGFieldMapping = z.infer<typeof tgFieldMappingSchema>;

// ── NodeRelationship: how a child entity relates to its parent ────────────
// Reused conceptually from output v3's pattern. Used by adapters that need
// explicit relationship typing (Attio reference fields, knowledge-graph edges).

const nodeRelationshipSchema = z.object({
  parentField: z.string().optional(),
  childField: z.string().optional(),
  type: z.enum(['reference', 'embed', 'attachment']),
  /**
   * Name of the edge connecting the parent action's target to this
   * child's target. For graph-shaped targets (KG, adapters whose
   * descriptor publishes references) the picker enumerates the names
   * of edges available from the parent type and stores the chosen one
   * here. The engine resolves the name back to a concrete edge at
   * evaluation time:
   *
   *   - KG target: scan ontology edges. Outbound name match implies
   *     parent is source (outgoing); inbound name match implies parent
   *     is target (incoming). Names are unique per direction.
   *   - Adapter target: scan the parent type's references for one with
   *     a matching `fieldId`. Adapter references are unidirectional, so
   *     a match is unambiguously outgoing.
   *
   * Direction is intentionally not stored — the name disambiguates it
   * and outbound/inbound look identical in the UI ("Person — mentors →"
   * regardless of which side of the underlying edge it is).
   *
   * Optional for back-compat with TGs authored before the picker
   * became edge-aware. When absent, the engine falls back to its
   * default behavior (using `parentField` / `childField` if set).
   */
  edgeName: z.string().optional(),
});

export type NodeRelationship = z.infer<typeof nodeRelationshipSchema>;

// ── Node taxonomy ─────────────────────────────────────────────────────────

export type ActionNode = {
  kind: 'action';
  id: string;
  targetTypeRef: string;
  /**
   * Per-action target override (M4b — multi-target movements). When set,
   * this action resolves its target adapter from THIS ref instead of the
   * evaluation-level `targetSchemaRef`. The override is inherited by the
   * action's children (linked writes land in their parent's graph), so a
   * child without its own `targetRef` writes through its parent's
   * effective target. Absent → the action uses whatever target its parent
   * (or the evaluation) established. Resolution honours the
   * `resolveAdapter` injection point and dry-run wrapping — see
   * `EvalContext.resolveTargetAdapter`.
   */
  targetRef?: SchemaRef;
  /**
   * Credentials for the `targetRef` adapter. Optional — when absent the
   * engine falls back to the credentialsId carried on the ref itself
   * (`adapter` / `dynamic` refs), mirroring `credentialsIdFromRef`.
   */
  targetCredentialsId?: string;
  mode?: 'assert' | 'read' | 'delete';
  traversal: TraversalStep[];
  fieldMappings: TGFieldMapping[];
  adapterConfig?: Record<string, unknown>;
  storeLink?: boolean;
  children: ChildEdge[];
  /**
   * Action-local uniqueness constraints — an opaque OR-of-AND of the
   * target adapter's own field names (`{ any: [{ all: [{ field, fuzzy? }] }] }`).
   * The engine unions these with the target adapter's native constraints
   * (`adapter.describe(recordType).uniquenessConstraints`) before driving
   * entity resolution. Lets authors add Listen-Fire-side identity logic on top of
   * what the target system enforces — e.g. "treat fuzzy name OR exact website
   * as identifying for Attio companies" even though Attio itself doesn't
   * enforce that. `field` names target fields (KG: property type ids; external
   * adapters: their native field ids).
   */
  uniquenessConstraints?: UniquenessConstraints;
};

type BranchNode = {
  kind: 'branch';
  id: string;
  filter: FilterExpression;
  match?: TranslationGraphNode;
  noMatch?: TranslationGraphNode;
};

export type TranslationGraphNode = ActionNode | BranchNode;

export type ChildEdge = {
  node: TranslationGraphNode;
  relationship: NodeRelationship;
};

// ── Recursive zod schemas ──────────────────────────────────────────────────
// Recursion uses z.lazy at the *reference sites* only (matching the pattern
// in output_v3/schemas.ts). Schema bodies themselves are not wrapped.

const actionNodeSchema: z.ZodType<ActionNode> = z.object({
  kind: z.literal('action'),
  id: z.string(),
  targetTypeRef: z.string(),
  targetRef: schemaRefSchema.optional(),
  targetCredentialsId: z.string().optional(),
  mode: z.enum(['assert', 'read', 'delete']).optional(),
  traversal: z.array(traversalStepSchema),
  fieldMappings: z.array(tgFieldMappingSchema),
  adapterConfig: z.record(z.string(), z.unknown()).optional(),
  storeLink: z.boolean().optional(),
  children: z.array(
    z.object({
      node: z.lazy((): z.ZodType<TranslationGraphNode> => translationGraphNodeSchema),
      relationship: nodeRelationshipSchema,
    }),
  ),
  uniquenessConstraints: uniquenessConstraintsSchema.optional(),
});

const branchNodeSchema: z.ZodType<BranchNode> = z.object({
  kind: z.literal('branch'),
  id: z.string(),
  filter: filterExpressionSchema,
  match: z.lazy((): z.ZodType<TranslationGraphNode> => translationGraphNodeSchema).optional(),
  noMatch: z.lazy((): z.ZodType<TranslationGraphNode> => translationGraphNodeSchema).optional(),
});

/**
 * Deprecation guard for the retired ExtractionNode kind. Any TG body that
 * still carries `kind: 'extraction'` parses through this branch and fails
 * with a clear migration pointer. This is intentionally permissive on the
 * shape (just `kind` + a passthrough) so the error fires on `kind` alone
 * rather than getting mangled by unrelated field mismatches.
 *
 * See plans/2026-05-19-tg-extraction-parity/gaps_inventory.md
 * ("ExtractionNode is dead") and `_execution/wave-0/F5-retire-extraction-node.md`.
 */
const deprecatedExtractionNodeSchema: z.ZodType<never> = z
  .object({ kind: z.literal('extraction') })
  .passthrough()
  .transform((_, ctx) => {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      message:
        "Translation-graph node kind 'extraction' (ExtractionNode) has been retired. " +
        "Use the `#extract` traversal step instead — it produces ephemeral source-side " +
        'positions inline within the TG. See plans/2026-05-19-tg-extraction-parity/.',
    });
    return z.NEVER;
  });

const translationGraphNodeSchema: z.ZodType<TranslationGraphNode> = z.union([
  actionNodeSchema,
  branchNodeSchema,
  deprecatedExtractionNodeSchema,
]);

// ── Trigger entries (pipeline_input.translation_graphs persisted shape) ────
// Per `plans/2026-05-07-structured-input-containers/`: a structured input's
// configuration is a list of *triggers*, each pairing a trigger kind
// (manual snapshot, webhook event, …) with a translation graph that runs
// when the trigger fires. Multiple triggers can share an objectType — a
// manual backfill TG and a live-webhook TG may translate the same Attio
// Person differently.
//
// The column name (`translation_graphs`) is a holdover from the earlier
// "one TG per object type" shape. The persisted value is now a TriggerEntry
// array; renaming the column is a follow-up tidy.

const triggerEntryKindSchema = z.enum(['manual', 'webhook', 'mutation', 'extraction']);

const triggerEntrySchema = z.object({
  /** Stable identifier per entry. Post-F7 this IS the
   *  `knowledge.trigger_entry.id` — i.e. the binding row that ties a
   *  consumer to a translation_graph mapping. Lets the engine route an
   *  inbound event to one specific binding on this consumer. */
  id: z.string(),

  /** Id of the underlying mapping (`knowledge.translation_graph.id`).
   *  Optional so existing code paths that synthesise TriggerEntries
   *  ad-hoc (tests, snapshot iteration shims) don't have to fill it; the
   *  storage helpers populate it on read. */
  translationGraphId: z.string().optional(),

  /** Which kind of source-side event fires this entry's TG.
   *  - `manual`: the user clicks "Snapshot now". Seeds the engine at the
   *    adapter's meta-position; the TG's root traversal walks meta → a
   *    collection edge to fan out into records.
   *  - `webhook`: the adapter dispatches an inbound event matching this
   *    entry's filter.
   *  - `mutation`: a KG commit hook emits a RecordMutationEvent matching
   *    this entry's filter (output-side containers,
   *    plans/2026-05-10-valuations-knowledge-sync/).
   *  - `extraction`: an extraction commit emits an ExtractionEvent for a
   *    newly-extracted message-typed node; the entry's filter narrows by
   *    message node type. Source is the extracted subgraph (with linkBack to
   *    the full KG); distinct from `mutation` because the relevant starting
   *    position is the message node, not any arbitrary affected KG node. */
  triggerKind: triggerEntryKindSchema,

  /**
   * Boolean Expression evaluated against the source graph / event payload.
   * - `manual`: scopes the snapshot fan-out (pushed down via the adapter's
   *   `translateFilter` on the relevant traversal step).
   * - `webhook`: selects which inbound events fire this trigger AND narrows
   *   polymorphic references at picker time.
   * - `mutation`: selects which KG mutation events fire this trigger.
   *   Evaluated against an event position with `meta` carrying
   *   `{nodeTypeId, changeKind, changedFields, actor, adapterType}` — so a
   *   filter like `meta.nodeTypeId == '<uuid>' && meta.changeKind != 'delete'`
   *   scopes by node type and excludes deletes.
   * - `extraction`: selects which extraction events fire this trigger by
   *   message node type — e.g. `meta.nodeTypeId == '<message-type-uuid>'`.
   * Absent ⇒ no filter.
   */
  filter: expressionSchema.optional(),

  /** TG body schemas (source/target + roots). The body lives inline so the
   *  storage layer doesn't need a separate table. `roots` are the directed
   *  pipeline-mode action tree, per-trigger (different triggers can fan
   *  out differently). NodeMappings + Edges (the event-mode map) live one
   *  level up on the consumer entity — see `pipelineEventBodySchema`. */
  sourceSchemaRef: schemaRefSchema,
  targetSchemaRef: schemaRefSchema,
  roots: z.array(translationGraphNodeSchema),

  /**
   * Trigger source alias — see `TranslationGraphRowBody.sourceAlias`. The
   * in-memory `TriggerEntry` carries it alongside the mapping body so
   * downstream projections (`entryToTranslationGraph`) can place it on the
   * resulting `TranslationGraphBody.sourceAlias`.
   */
  sourceAlias: z.string().min(1).optional(),

  /** Execution mode for this trigger.
   *   - `pipeline` (default): fan down from `roots` (existing behavior).
   *   - `event`: re-assert the changed entity plus its potentially-changed
   *      edges, consuming the consumer-level `tg_event_body`
   *      (nodeMappings + edges shared across all event-mode triggers on
   *      the same input/output). Adapter answers FK-ownership +
   *      change-relevance; runtime prunes traversals.
   *   Defaults to `pipeline` for back-compat. */
  executionMode: z.enum(['pipeline', 'event']).optional(),
});

export type TriggerEntry = z.infer<typeof triggerEntrySchema>;

// ── TranslationGraph row body (the JSONB shape persisted to the table) ─────
// F7 split: the row body is now a pure mapping (sourceSchemaRef,
// targetSchemaRef, roots). Trigger metadata moved to knowledge.trigger_entry.

export const translationGraphRowBodySchema = z.object({
  sourceSchemaRef: schemaRefSchema,
  targetSchemaRef: schemaRefSchema,
  roots: z.array(translationGraphNodeSchema),
  /**
   * Lexical alias the trigger declaration binds to the source root
   * position (the `msg` in `trigger: source AS msg`). See
   * `translationGraphBodySchema.sourceAlias` for the full contract — this
   * is the persistence-level field; the engine reads the same name off
   * `TranslationGraphBody` after projection (`entryToTranslationGraph` /
   * `runReferencedMapping`).
   *
   */
  sourceAlias: z.string().min(1).optional(),
});

export type TranslationGraphRowBody = z.infer<typeof translationGraphRowBodySchema>;

// F7 removed the legacy `typed_translation_graphs` aliases and
// `parseTriggerEntriesLenient` — TGs no longer live as JSONB on the
// pipeline_input/pipeline_output rows; the table-backed loaders speak
// the typed shape directly.

// ── SchemaDescriptor: what an adapter exposes about its schema ─────────────
// Per Layer 2 §2.6 + critique §C3 (framework consumes descriptor abstractly;
// adapter generates it however — introspection or hardcoded).

const schemaFieldKindSchema = z.enum([
  'string',
  'number',
  'boolean',
  'date',
  'json',
  'enum',
  'reference',
  /**
   * File — typed binary handle. Mirrors `ExpressionType { kind: 'file' }`
   * so adapter-published file fields (e.g., the Email attachment's `data`
   * slot, Slack file's `data` slot, Attio attachment slots) flow through
   * the editor as a first-class kind. The field-mapping editor uses this
   * to route File-typed expressions only into File-typed target fields
   * and surface an inline error on mismatch (E5, wave-2).
   *
   */
  'file',
  /**
   * A named scalar the module owns and parses: a cron schedule, a mailbox
   * key. The field says which in `owned`; the catalog projects it as
   * `{ kind: 'owned', name, owner }`, the owner being the module.
   */
  'owned',
  /**
   * A record held as the field's value, of the type `record.typeId` names
   * (a change's row before and after): read on with `.`, never fetched. A
   * record reached by a fetch is a reference, an edge.
   */
  'record',
]);

export type SchemaFieldKind = z.infer<typeof schemaFieldKindSchema>;

/**
 * UI rendering hint for a field. The editor uses this to pick the
 * input control independently of the underlying `kind` (which is the
 * runtime/storage type). Most fields can leave it unset and the editor
 * picks a default based on `kind`.
 *
 *   - `prompt`     — long-form text with embed-token support (used for
 *                     LLM prompt fields like Note titlePrompt /
 *                     contentPrompt). The editor renders a
 *                     prompt-aware textarea.
 *   - `textarea`   — plain multi-line string (no embed support).
 *   - `select`     — closed enum, rendered as a dropdown rather than
 *                     a free-text input. Useful when `kind: 'string'`
 *                     but values are constrained.
 *   - `string`/`number`/`boolean`/`date`/`json` — explicit overrides
 *                     for when `kind` doesn't fit (rare).
 *
 * This slot replaces v3's `FieldDefinition.type` discriminator on the
 * adapter-registry path and lets the editor consume the descriptor as
 * the single source of truth.
 */
const schemaFieldUiHintSchema = z.enum([
  'string',
  'textarea',
  'prompt',
  'select',
  'number',
  'boolean',
  'date',
  'json',
]);

/**
 * Where a writable field lands at the adapter's write boundary.
 *
 *   - `{ kind: 'node' }` — property anchored to the action's target
 *     node (the default; omit `anchor` and the adapter treats it as
 *     node-anchored).
 *   - `{ kind: 'edge', edgeTypeId, side }` — property anchored to the
 *     edge between the action's target node and one of its
 *     neighbours. The KG adapter surfaces these on actions whose
 *     `parentLink.edgeName` resolves to the same edge type; the write
 *     path keys the `knowledge.property` row on `edge_id` instead of
 *     `node_id`.
 *
 * `side` records which end of the edge the action's target sits on
 * relative to the edge type's declared direction: `target` when the
 * action's target type matches `edge_type.target_node_type_id`
 * (i.e. the outgoing reference walked the edge into us) and `source`
 * when it matches `edge_type.source_node_type_id` (incoming
 * reference). The engine uses this to disambiguate edges that share a
 * single edge type but might be authored against from either end.
 *
 */
const fieldAnchorSchema = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('node') }),
  z.object({
    kind: z.literal('edge'),
    edgeTypeId: z.string(),
    side: z.enum(['source', 'target']),
  }),
]);

/**
 * The effect row a function whose BODY is not a movement declares for itself —
 * a plugin, an adapter's field function. The inferred row's written twin: the
 * same five facts the checker derives by walking a movement, stated where the
 * body cannot be walked.
 *
 * `reads`/`writes` name synthetic sources in author-facing words ("the web"),
 * not instances: a declaration is written once and cannot know which graphs the
 * movement calling it constructed.
 */
const declaredEffectRowSchema = z.object({
  reads: z.array(z.string().min(1)).optional(),
  writes: z.array(z.string().min(1)).optional(),
  ai: z.boolean().optional(),
  now: z.boolean().optional(),
  suspend: z.boolean().optional(),
}) satisfies z.ZodType<DeclaredEffectRow>;

// ── Field functions: adapter-provided expression functions, scoped to a
// ── writable field (e.g. Slack's `SLACK_MESSAGE`).
//
// A field function is an ordinary expression function whose scope is one field
// and whose body lives on the adapter. This descriptor is the *advertisement*
// of one — pure, serialisable data (no closures) so it crosses the remote-
// adapter wire on `describe()` unchanged. It feeds three consumers from one
// source: runtime resolution (the engine binds the name to the adapter's
// `invokeFieldFunction`), the validator (a non-built-in function is only valid
// on a field that advertises it), and discoverability (editor palette +
// authoring handbook). The *body* is `Adapter.invokeFieldFunction`.
const fieldFunctionParamSchema = z.object({
  name: z.string(),
  /** `string` — coerced to a string (the brief). `value` — a bare value
   *  passed through verbatim (the adapter never interprets it). */
  kind: z.enum(['string', 'value']),
  /** When true this is the trailing variadic parameter (e.g. `…data`). */
  variadic: z.boolean().optional(),
  doc: z.string(),
});

const fieldFunctionDescriptorSchema = z.object({
  /** The call name authors type, e.g. `SLACK_MESSAGE`. */
  name: z.string(),
  displayName: z.string(),
  /** One line for the palette + handbook. */
  summary: z.string(),
  params: z.array(fieldFunctionParamSchema),
  /** What the function returns; omitted means the field's own `kind`. The
   *  return is coerced to the field at the write boundary regardless. */
  returnKind: schemaFieldKindSchema.optional(),
  /**
   * What invoking it may do — the DECLARED effect row, the same one a plugin
   * carries, for the same reason: the body lives on the adapter
   * (`invokeFieldFunction`), so nothing can walk it.
   *
   * Declare it truthfully: `SLACK_MESSAGE` writes its text with a model, so
   * it declares `ai`. A function that only rearranges the arguments it was
   * given declares the EMPTY row — a claim, and a useful one: an empty
   * declared row is purity, where an absent one is nobody having said.
   *
   */
  effects: declaredEffectRowSchema.optional(),
});
export type FieldFunctionDescriptor = z.infer<typeof fieldFunctionDescriptorSchema>;

/** What a field's source filters by: the FilterOperator universe, incl.
 *  WITHIN (recency), and `containsAny`. Mirrors `movement-lang/expression/types`'
 *  `CapabilityOperator` at the runtime boundary. */
const filterOperatorSchema = z.enum([
  'eq', 'neq', 'contains', 'gt', 'gte', 'lt', 'lte', 'exists', 'in', 'within',
  // An OR of CONTAINS on the field, taken together.
  'containsAny',
]);

/**
 * A field's own filter/order capability in the source system (chunk 4 of the
 * adapter-capability-contract plan). Rides the field descriptor `describe()`
 * already returns. See `movement-lang/expression/types`' `FieldCapability`.
 */
const fieldCapabilitySchema = z.object({
  filterOperators: z.array(filterOperatorSchema).optional(),
  orderable: z.boolean().optional(),
}) satisfies z.ZodType<FieldCapability>;

const edgePushModeSchema = z.enum(['bounded', 'native']);

/**
 * Whether — and how — filter/order/limit push across one relationship (chunk 4).
 * Combined by the checker with the target type's per-field `fieldCapability`.
 * See `movement-lang/expression/types`' `EdgeCapability`.
 */
const edgeCapabilitySchema = z.object({
  filter: edgePushModeSchema.optional(),
  order: edgePushModeSchema.optional(),
  supportsLimit: z.boolean(),
  naturalOrder: z
    .object({ field: z.string(), direction: z.enum(['asc', 'desc']) })
    .optional(),
  ceiling: z.number().int().positive().optional(),
}) satisfies z.ZodType<EdgeCapability>;

/**
 * What an edge's members are inherently ordered BY. A DIFFERENT fact from
 * `edgeCapabilitySchema.order`, which says only that an authored ORDER BY can
 * be pushed to the source. See `movement-lang/expression/types`' `EdgeSequencing`
 * for the distinction and the declaration rule.
 */
const edgeSequencingSchema = z.enum([
  'chronological',
  'document',
  'arrival',
]) satisfies z.ZodType<EdgeSequencing>;

export const schemaFieldDescriptorSchema = z.object({
  fieldId: z.string(),
  displayName: z.string(),
  kind: schemaFieldKindSchema,
  /** With `kind: 'enum'`: a CLOSED list. A literal not in it is an error
   *  (`MOV_ENUM_UNKNOWN_VALUE`); with `cardinality: 'many'`, each tag of a list
   *  is checked. Example: `enumValues: ['cursed', 'heavy'], cardinality: 'many'`. */
  enumValues: z.array(z.string()).optional(),
  /**
   * OPEN known-values (distinct from `enumValues`, a closed set): live values
   * the adapter could enumerate (Slack channel names, select options) that
   * hint + soft-check authoring — an unknown string literal draws a WARNING
   * with a did-you-mean, while values matching `knownValuePattern` (ids) and
   * computed expressions stay legal. Best-effort: omit when the listing
   * fails; the field then checks as plain text.
   */
  knownValues: z.array(z.string()).optional(),
  knownValuePattern: z.string().optional(),
  referenceTargetType: z.string().optional(),
  writable: z.boolean(),
  /**
   * Whether this field carries a value a movement can READ off the position.
   * Absent ⇒ true (every field is readable unless the adapter says
   * otherwise). Set `readable: false` on a WRITE-ONLY field — a value that
   * exists only to be set in a write, never to be read back (WhatsApp's
   * send-side `File`: outbound media rides the send; inbound media lives on
   * the `attachments` edge). The projection keeps the field on the write
   * shape but drops it from the readable position, so a read is caught at
   * check time (MOV_WRITE_ONLY_PROPERTY) instead of silently yielding null.
   */
  readable: z.boolean().optional(),
  /**
   * For WRITES: `true` says a write must give this field. Says nothing about
   * reads: a field a read may find missing needs `mayBeAbsent`, whatever
   * `required` is. Example: `required: true, mayBeAbsent: true` is a field
   * every create gives but a read can still miss.
   */
  required: z.boolean(),
  /**
   * A read of this type must pin this field in its WHERE with `==`
   * (`-[r:search_issues WHERE r.query == …]->`): the source takes it as an
   * argument of the read, not as a filter over records it could list. The
   * checker refuses a read that does not (MOV_HOP_PIN_REQUIRED). Absent ⇒
   * false. Writes are unaffected (`required` is the write's own rule).
   */
  pinned: z.boolean().optional(),
  /**
   * Where this writable field lands at the adapter's write boundary.
   * Optional; omitted means node-anchored (the universal case for
   * external adapters and most KG fields).
   *
   * KG edge-property fields set `{ kind: 'edge', edgeTypeId, side }`
   * so the write path can route the value to `property.edge_id`
   * rather than `property.node_id`. Authors write field mappings
   * against edge fields the same way as node fields — the marker is
   * an internal write-routing concern, not an authoring distinction.
   */
  anchor: fieldAnchorSchema.optional(),
  /**
   * Field arity. Mirrors `SchemaReferenceDescriptor.cardinality` so fields
   * and references share one mental model for "many of X". When omitted,
   * defaults to 'one'. For 'many':
   *   - reads via `getFieldValue` return an array of `kind`-typed values.
   *   - writes via `createRecord`/`updateRecord` receive an array.
   *   - `compare.eq`/`neq` between two multi values is set-equality;
   *     `compare.in` is any-of (membership).
   *   - when a multi value flows into a scalar destination, the engine
   *     joins it with ', ' at the write boundary. Scalar → multi wraps
   *     in a one-element array.
   *
   * Only `string` multi is supported on the KG side today (via
   * `property.value_text_array`); other kinds will become supported when
   * the KG schema gains the corresponding array columns.
   */
  cardinality: z.enum(['one', 'many']).optional(),
  /** Optional UI rendering hint — see `schemaFieldUiHintSchema`. */
  uiHint: schemaFieldUiHintSchema.optional(),
  /**
   * Whether the editor should render this field on root actions only
   * (some adapter-config fields, like an Attio Note's contentPrompt,
   * make sense on a child action; others, like a Connection select,
   * only make sense at the root). Mirrors v3's
   * `FieldDefinition.hideForRootNode` / `hideForChildNode`.
   */
  hideOn: z.enum(['root', 'child']).optional(),
  /**
   * Optional placeholder + description, surfaced inline by the editor.
   * Replaces v3's `FieldDefinition.placeholder` / `description`.
   */
  placeholder: z.string().optional(),
  description: z.string().optional(),
  /**
   * Adapter-provided expression functions available *only* when mapping this
   * field — e.g. Slack advertises `SLACK_MESSAGE` on its message `text`
   * fields. Authors call them like any function (`SLACK_MESSAGE("…", …data)`);
   * outside these fields the name is simply unknown. The bodies live on the
   * adapter (`invokeFieldFunction`). See `fieldFunctionDescriptorSchema`.
   *
   */
  functions: z.array(fieldFunctionDescriptorSchema).optional(),
  /**
   * What the movement language may ask of THIS field — the operators the source
   * can filter it by server-side, and whether it can order by it (chunk 4).
   * Used by the checker (combined with the edge's push mode) to gate and
   * suggest WHERE / ORDER BY. Absent ⇒ unknown ⇒ silent best-effort. Relevant
   * to `native` edges; a `bounded` edge filters any field via the shared unit.
   */
  capability: fieldCapabilitySchema.optional(),
  /**
   * With `kind: 'owned'`: the scalar's name (`Cron`), and the least the
   * module says of its values, a pattern every one matches. `format`: a
   * format the checker knows its values are written in (`cron`, a five-field
   * schedule; `timeZone`, an IANA zone), so a literal is validated as the
   * module would, whatever the scalar is named.
   */
  owned: z.object({ name: z.string().min(1), allowPattern: z.string().optional(), format: z.enum(['cron', 'timeZone']).optional() }).optional(),
  /** With `kind: 'record'`: the type of the record it holds, by its type id. */
  record: z.object({ typeId: z.string().min(1) }).optional(),
  /** For READS: `true` says a read may find the field missing (a change's
   *  row before, when the row was created; an optional number), so the
   *  checker types it as possibly absent and a program tests it first.
   *  Absent ⇒ false, however `required` is set. Example:
   *  `{ fieldId: 'Hp', kind: 'number', writable: true, required: false, mayBeAbsent: true }`. */
  mayBeAbsent: z.boolean().optional(),
  /** With `kind: 'string'` or `'number'`: the module vouches for the value
   *  under these names (`claim:email/address`). A brand narrows the type, as
   *  TypeScript's intersection does; a name is compared whole, never parsed. */
  brands: z.array(z.string().min(1)).min(1).optional(),
  /** The release that changed what the field holds, and how, as a check for
   *  an upgrade from before it warns where a program reads it (gmail's
   *  `Labels`: label ids before 0.13, names since). `unchangedValues` are
   *  the values a program may compare the field with that mean what they
   *  meant before (the mailbox's own labels): a comparison with literals all
   *  among them is not warned. */
  changedIn: z.object({ release: z.string().min(1), note: z.string().min(1), unchangedValues: z.array(z.string().min(1)).optional() }).optional(),
}).superRefine((field, ctx) => {
  if ((field.kind === 'owned') !== (field.owned !== undefined)) {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['owned'],
      message: `'${field.displayName}': 'owned' names the scalar of a field of kind 'owned', and only of one`,
    });
  }
  if (field.brands !== undefined && field.kind !== 'string' && field.kind !== 'number') {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['brands'],
      message: `'${field.displayName}': 'brands' narrow a string or a number, and this field is of kind '${field.kind}'`,
    });
  }
  if ((field.kind === 'record') !== (field.record !== undefined)) {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['record'],
      message: `'${field.displayName}': 'record' names the type of a field of kind 'record', and only of one`,
    });
  }
});

export type SchemaFieldDescriptor = z.infer<typeof schemaFieldDescriptorSchema>;

/**
 * The refusal of a field of kind `owned` that names no scalar: it would
 * project as nothing, leaving its position open. Nothing zod-parses an
 * adapter's answer at run time, so describe refuses it here (listen-fire's
 * describe says the same).
 */
export function unreadableOwnedField(field: Pick<SchemaFieldDescriptor, 'kind' | 'displayName' | 'owned'>): string | undefined {
  return field.kind === 'owned' && !field.owned?.name
    ? `'${field.displayName}' is of kind 'owned' but declares no 'owned.name': name the scalar its adapter parses`
    : undefined;
}

/**
 * The refusal of a field of kind `record` that names no type: it would
 * project as nothing (listen-fire's describe says the same).
 */
export function unreadableRecordField(field: Pick<SchemaFieldDescriptor, 'kind' | 'displayName' | 'record'>): string | undefined {
  return field.kind === 'record' && !field.record?.typeId
    ? `'${field.displayName}' is of kind 'record' but declares no 'record.typeId': name the type of the record it holds`
    : undefined;
}

/**
 * What an edge, or an entry point's root collection, says about being
 * listened to and about being listed under a listen (movement-lang
 * `EdgeListening`). Every number is a default the operator's lf.yaml
 * overrides. `unreadableListening` refuses what cannot mean what it says.
 */
const listeningDeclarationShape = {
  /**
   * Absent means bounded: the edge holds what one record has. `false`: it
   * spans more than any listen should range over (every schedule, every
   * team's mail), and only a filter on `boundedBy` narrows it.
   */
  bounded: z.boolean().optional(),
  /** The landing's fields whose `==` or `IN [literals]` make an unbounded
   *  edge bounded. */
  boundedBy: z.array(z.string()).optional(),
  /** How arrivals reach the host: pushed to the connection, pushed per scope
   *  (a table), or polled every `pollEverySeconds`. */
  delivery: z.enum(['connection', 'scope', 'polled']).optional(),
  pollEverySeconds: z.number().optional(),
  /** The earlier hops' edges whose records an arrival carries, outermost
   *  first: a filter on one of them is judged on the arrival. */
  carries: z.array(z.string()).optional(),
  /** A `delivery: scope` edge subscribed per record an earlier hop, this
   *  edge named, landed on (Airtable's `Changes` per base: `Bases`), not per
   *  record it hangs off: on every path to it, that hop comes before it. */
  scopedBy: z.string().optional(),
  /** An arrival names the record it is about. */
  attributes: z.boolean().optional(),
  /** Each arrival is sent to an address its sender chose (mail's
   *  plus-suffix): one no listen's WHERE takes is told at the default log
   *  level, on any other edge only under `LF_LOG=debug`. */
  addressed: z.boolean().optional(),
  /** How a listen learns its members changed, so a filter on it as an
   *  earlier hop is re-resolved: declared only where listing it is cheap (a
   *  base's tables; never every message in a workspace). `"pushed"`: the
   *  module reports each member created, renamed or removed, so a listen
   *  re-resolves on the report and never on a clock. `{ relistEverySeconds }`:
   *  its members are re-listed this often. */
  membersChange: z.union([z.literal('pushed'), z.object({ relistEverySeconds: z.number() })]).optional(),
};

/** Why a reference that declares a key 0.13 retired is refused (listen-fire's
 *  describe refuses it in the same words). */
export function retiredReferenceKey(name: string, key: RetiredReferenceKey): string {
  const instead =
    key === 'resolvesEmpty'
      ? 'a deleted record leaves the wait waiting on every edge, so there is nothing to declare: drop it'
      : "declare 'listenable: true' (and, optionally, 'identity': the landing's field that names an arrival)";
  return `'${name}' declares '${key}', retired in 0.13: ${instead}`;
}

const RETIRED_REFERENCE_KEYS = ['awaitable', 'watchable', 'resolvesEmpty'] as const;

/** The keys 0.13 retired from an entry point and from a manifest: each said
 *  what a settings listen could hear. */
export const RETIRED_ENTRY_KEYS = ['fires', 'firesOn'] as const;
export const RETIRED_MANIFEST_KEYS = ['subscribableEvents', 'defaultSubscribedEvents', 'listenConfig', 'subscriptionScopeKeys'] as const;

/** Why an entry point (or, `name` its adapter, a manifest) that declares a key
 *  0.13 retired is refused; undefined when it declares none (listen-fire's
 *  describe refuses it in the same words, retired_entry_key.cases.json). */
export function retiredEntryKey(name: string, declared: object, keys: readonly string[]): string | undefined {
  const retired = keys.find((key) => key in declared);
  return retired === undefined
    ? undefined
    : `'${name}' declares '${retired}', retired in 0.13: declare a listenable edge (and the settings it replaces in 'listenSettingsBecome')`;
}
/** Why a module that lists two different types under one id is refused:
 *  the id is a type's one identity, so the connection could not say which of
 *  the two a record stamped with it is. One entry listed twice alike is one
 *  type (listen-fire's describe refuses it in the same words, `one_type_per_id`). */
export function oneTypePerId(entries: readonly SchemaEntryPoint[]): string | undefined {
  for (const [at, entry] of entries.entries()) {
    const other = entries.slice(0, at).find((earlier) => earlier.typeId === entry.typeId && canonicalJson(earlier) !== canonicalJson(entry));
    if (other !== undefined) {
      return `lists two different types under the id '${entry.typeId}' ('${other.displayName}' and '${entry.displayName}'): give each type its own id`;
    }
  }
  return undefined;
}
export type RetiredReferenceKey = (typeof RETIRED_REFERENCE_KEYS)[number];

/** A retired key is refused rather than stripped: a module still declaring it
 *  would otherwise lose the capability without a word. */
function refuseRetiredReferenceKeys(input: unknown, ctx: z.RefinementCtx): unknown {
  if (typeof input !== 'object' || input === null) return input;
  const named = 'name' in input && typeof input.name === 'string' ? input.name : 'fieldId' in input ? String(input.fieldId) : 'a reference';
  for (const key of RETIRED_REFERENCE_KEYS) {
    if (key in input) ctx.addIssue({ code: z.ZodIssueCode.custom, path: [key], message: retiredReferenceKey(named, key) });
  }
  refuseRetiredEntryKey(named, input, ctx);
  return input;
}

/** A reference or an entry point still declaring `fires`/`firesOn` is
 *  refused by name, as listen-fire's describe refuses it. */
function refuseRetiredEntryKey(named: string, input: object, ctx: z.RefinementCtx): void {
  const refusal = retiredEntryKey(named, input, RETIRED_ENTRY_KEYS);
  const key = RETIRED_ENTRY_KEYS.find((retired) => retired in input);
  if (refusal !== undefined && key !== undefined) ctx.addIssue({ code: z.ZodIssueCode.custom, path: [key], message: refusal });
}

function refuseRetiredEntryPointKeys(input: unknown, ctx: z.RefinementCtx): unknown {
  if (typeof input !== 'object' || input === null) return input;
  refuseRetiredEntryKey('typeId' in input ? String(input.typeId) : 'an entry point', input, ctx);
  return input;
}

const referenceDescriptorFieldsSchema = z.object({
  fieldId: z.string(),
  targetTypeId: z.string(),
  /**
   * The FULL set of types this ONE edge can land on, when it can land on more
   * than one — an Attio record-reference attribute allowed on both People and
   * Companies. The movement projection turns it into a real union: a
   * `polymorphic` edge whose target is a union of these types, narrowed by an
   * `IS` test, with linked writes still demanding an explicit type.
   *
   * ADDITIVE and OPTIONAL: absent means the reference lands on exactly one
   * type and `targetTypeId` is the whole fact, which is what every adapter
   * (and every remote-adapter manifest already on the wire) says today.
   *
   * Two rules keep the two fields from becoming two facts:
   *
   *   - at least two members — a one-member set is a single-target reference,
   *     so PRESENCE alone is the polymorphism fact and no consumer has to
   *     re-derive it by counting;
   *   - `targetTypeId` must be one of them — a consumer that reads only the
   *     single field is then narrower than the truth but never WRONG about it,
   *     which is the difference between under-reporting and lying.
   */
  targetTypeIds: z.array(z.string()).optional(),
  cardinality: z.enum(['one', 'many']),
  /**
   * Beside `cardinality: 'one'`: the edge holds exactly one record, never none.
   * Without it, `'one'` holds one or none, which is what modules mean by it
   * today. Refused beside `'many'`. Absent says nothing; the checker is told
   * the count as `holds` (docs/contracts/catalog-snapshot.md).
   */
  neverEmpty: z.boolean().optional(),
  /**
   * The declaring type cannot exist without this edge — a required
   * FK/reference field IS a required edge (the movement language's
   * projection rule). Set from what the adapter honestly exposes: Attio's
   * per-attribute `is_required` on record-reference attributes; KG
   * scoping edges (`edge_type.scopes`) on the scoped type's incoming
   * reference. Absent when the system declares nothing (not proof the
   * edge is optional).
   */
  required: z.boolean().optional(),
  /** Direction the reference walks at runtime. Defaults to `'outgoing'`
   *  — the universal case. KG-source adapters that surface incoming
   *  edges (so the editor can offer `Companies ← employs ← People`)
   *  set this to `'incoming'`. */
  direction: z.enum(['outgoing', 'incoming']).optional(),
  /** Display name for the reference — used by formula serialization and
   *  the edge picker. When omitted, `fieldId` is the display name.
   *  KG bidirectional edges set this to `outbound_name` (when
   *  `direction === 'outgoing'`) or `inbound_name` (when incoming);
   *  external adapter references usually leave it unset so `fieldId`
   *  doubles as the name. */
  name: z.string().optional(),
  /** Optional human description of the edge, surfaced by the editor's
   *  caret hints. Adapters MAY supply one; KG edges carry the ontology's
   *  `description`. Omitted when there's nothing to say. */
  description: z.string().optional(),
  /** Property descriptors for the EDGE itself (not the destination
   *  node). KG edges can carry properties (e.g. `since: date`,
   *  `weight: number`); adapter references usually don't. Used by the
   *  editor's `edge.X` autocomplete inside `-[:Edge WHERE …]->`
   *  clauses, and by the engine when evaluating `edge_property`
   *  expressions during traversal. */
  edgeFields: z.array(schemaFieldDescriptorSchema).optional(),
  /**
   * Field ids on the *reference holder's* record that back this edge —
   * the fields the engine watches to decide whether a change event could
   * have affected this edge. Used by event-mode execution to prune
   * traversals:
   *
   *
   * Examples:
   *
   *   - Attio Person's `parent_object` reference → `backingFields: ['parent_object']`
   *   - Attio Deal's `associated_people` relation → `backingFields: ['associated_people']`
   *   - KG ontology edges → `backingFields: undefined` (KG mutations
   *     identify edge changes by edge id, not field id)
   *
   * Presence/absence carries FK-ownership semantics: a side whose
   * reference has no backing fields cannot have caused this edge to
   * change from a webhook on that side. Both sides of a many-to-many
   * may each carry their own backingFields.
   *
   * Optional. When undefined, the engine treats every change to the
   * reference holder as potentially affecting the edge (safe default,
   * no pruning).
   */
  backingFields: z.array(z.string()).optional(),
  /**
   * What the movement language may ask of THIS relationship — filter/order/
   * limit, answered live by the adapter (chunk 4). Absent ⇒ unknown ⇒ gating
   * degrades to silent best-effort, exactly like schema today. The adapter
   * declares a field filterable whether it pushes the predicate natively or
   * runs the shared filter unit over a bounded result; the consumer only needs
   * to know the adapter has committed to satisfying it.
   */
  capability: edgeCapabilitySchema.optional(),
  /**
   * Whether walking this edge hands back its members in an INHERENT order,
   * and what that order is. Absent ⇒ unordered — the safe default.
   *
   * Distinct from `capability.order`, which is about PUSHDOWN ("an authored
   * ORDER BY reaches the source"). An edge can be sequenced without being
   * order-pushable (Slack channel messages) and order-pushable without being
   * sequenced (an Attio company's people). Consumers must not read one as the
   * other.
   *
   * The declaration rule for adapter authors: set this only when the fetch
   * path ACTUALLY returns that order today — an explicit sort, a SQL ORDER BY,
   * or a provider call documented to return ordered results. Never because the
   * domain sounds ordered. Under-declaring costs an author an explicit ORDER
   * BY; over-declaring silently blesses a fold over an arbitrary sequence.
   *
   * Meaningless on a single-valued (`cardinality: 'one'`) reference — leave it
   * absent there.
   *
   */
  sequenced: edgeSequencingSchema.optional(),
  /**
   * Whether TRAVERSING this edge reads anything. Absent ⇒ true. Set
   * `readable: false` on a WRITE-ONLY edge — one that exists purely as a
   * create path with no read API behind it (WhatsApp's `replies` /
   * `reactions` / `typing`, Telegram's `replies`): traversal would silently
   * yield nothing, so the checker rejects the read instead
   * (MOV_WRITE_ONLY_EDGE). Writes along the edge are untouched.
   */
  readable: z.boolean().optional(),
  /**
   * This edge leads from an EVENT node to the record the event is ABOUT — the
   * one hop that turns "a change happened" into "here is the thing that
   * changed". Declared on `Record Change`'s `Record` reference by every
   * adapter whose events arrive as a node (kg, airtable).
   *
   * DECLARED, never inferred. A checker that recognised the edge by its name
   * would be parsing a magic string — `'Record'` is a display name an adapter
   * is free to spell differently, and the moment one does, the inference is
   * wrong rather than absent. The flag is only ever COMPARED.
   *
   * What consumes it: a listen's `fields:` filter names properties of the
   * RECORD, not of the event node, so the checker validates those names one
   * hop along this edge. An event surface that declares no subject edge keeps
   * the older reading (the names belong to the landed position itself), which
   * is right for an adapter whose listen fires the record directly.
   *
   */
  subject: z.boolean().optional(),
  /**
   * THE write promise for this edge, and it must be EXPLICIT.
   * **Absent ⇒ READ-ONLY** — no write promise at all. `true` ⇒ a movement may
   * write along this edge (a linked write: create the target, or link an
   * existing one).
   *
   * An absent flag must never become an affirmative claim, so there is no
   * default-true here and no second flag: `writable` CONSUMED the retired
   * `creatable`, which is why `true` is what gates a linked write
   * (`createShapes` / `writableEdgesOf`) rather than a separate fact.
   *
   * The two halves of that promise are separable, and `linkable` is where an
   * adapter withdraws the second one.
   *
   */
  writable: z.boolean().optional(),
  /**
   * Whether two records that ALREADY EXIST can be joined along this edge —
   * `link a -[:e]-> b` and its inverse `unlink`.
   *
   * **Absent ⇒ the `writable` promise covers link too**, which is what that
   * promise has always said: "a linked write may create the target along this
   * edge, or link an existing one". `false` WITHDRAWS the second half, and the
   * checker refuses `link`/`unlink` along the edge, naming it.
   *
   * The distinction was parked on the reading that an edge which can only LINK
   * over-promises create. The live case is the mirror: Affinity's list
   * membership is made by adding a company to a list — there is no way to point
   * an entry that already exists at a different list — so `write
   * co-[:List Entries]-> { … }` is real and `link co -[:List Entries]-> entry`
   * can only fail at run time. An edge that promises what it cannot do is worth
   * saying at check time, and only the adapter can say it.
   *
   * Meaningless without `writable: true` — a read-only edge is already refused.
   */
  linkable: z.boolean().optional(),
  /** Writing along this edge performs an ACTION, not a record write —
   *  nothing materialises, nothing reads back (WhatsApp typing). Only
   *  meaningful with `writable: true`. */
  ephemeral: z.boolean().optional(),
  /** This edge resolves a LIVE record (a fetch by id) — so it is present only
   *  on event variants whose action leaves a record to fetch (create/update),
   *  and excluded from the `delete` variant. Default false. */
  requiresLiveRecord: z.boolean().optional(),
  /**
   * The module ANNOUNCES ARRIVALS on this edge: it can be listened to and
   * awaited, and the module wakes what waits on it. Separate from whether the
   * edge can be LISTED, which is `readable`: an edge may be one, the other, or
   * both. An email's `Replies` is both; a table's `Changes` only announces.
   *
   * It takes the place of the retired `awaitable` and `watchable`, which every
   * declarant set together; a reference that still carries either is refused,
   * naming this one.
   */
  listenable: z.boolean().optional(),
  /**
   * Whether the module can list the arrivals since a mark it hands out. Without
   * one, an arrival announced while nobody was listening is lost.
   */
  cursor: z.boolean().optional(),
  /** The landing's field that names an arrival, so a repeat is dropped. */
  identity: z.string().optional(),
  /**
   * The landing's field that changes when an arrival changes. Without one,
   * only a new member counts as an arrival.
   */
  version: z.string().optional(),
  ...listeningDeclarationShape,
  /**
   * This edge's LANDING TYPE is generic over the CONSTRUCTION SITE: the literal
   * value(s) a write body gives `field` fix what the landing looks like. The
   * ask `Response` is the first declarant — `Choose`'s answer is an enum of the
   * very `Options` that ask offered, `Provide`'s is the scalar its `Answer
   * Type` names.
   *
   * DECLARATIVE, exactly like `discriminatedWrite`: the adapter says WHICH body
   * field parameterizes the landing, so no checker ever has to know a field by
   * name. What the literals MEAN stays with the adapter (`askResponseDescriptorFor`);
   * the host resolves each write it can see and grafts the synthesized position,
   * and the checker only looks it up. A non-literal value is the "computed at
   * run time" case, and `onNonLiteral` says what that costs: `'error'` mirrors a
   * precondition `createRecord` already enforces (a computed `Answer Type` fails
   * live either way); `'warn'` is a write that runs but loses its typed landing
   * (a `Form` over computed `Fields` answers one opaque value rather than a
   * property per name); absent lands the base type silently, which is honest
   * only where nothing was promised.
   *
   * `field` names the WRITE-BODY field (the descriptor's `displayName`, which is
   * what an author types), not the internal `fieldId`.
   *
   */
  genericOver: z
    .object({ field: z.string(), onNonLiteral: z.enum(['error', 'warn']).optional() })
    .optional(),
  /**
   * Fields of this edge's LANDING that take the literals the write it hangs
   * off wrote at a path. `{ at: ['Actions', 'Value'], from: 'Buttons[].Value' }`
   * types the `Value` of each action an interaction carries as an enum of the
   * `Value`s of the buttons that message was written with.
   *
   * `at` walks from the landing by edge names and ends at the field. `from`
   * names the WRITE-BODY field (its `displayName`), `[]` going into each entry
   * of a list and `.` into a field of an entry. Like `genericOver`, nothing
   * here names a field the checker knows: the module says both ends.
   */
  literalsFrom: z.array(z.object({ at: z.array(z.string()).min(1), from: z.string() })).optional(),
  /**
   * The WRITE-BODY field (its `displayName`) of the record this edge hangs off
   * that names a node declared in the program (`Fields: Refund`): each record
   * landing here has that node's fields too, typed as the node declares them.
   * The field is a writable `json` field; the engine sends it the node's
   * fields, `{ fields: { <name>: <field type> } }`, as its value. A form's
   * submissions typed by the form's fields.
   */
  answerShapeFrom: z.string().min(1).optional(),
}).superRefine((reference, ctx) => {
  if (reference.neverEmpty === true && reference.cardinality !== 'one') {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['neverEmpty'],
      message: `'${reference.name ?? reference.fieldId}' declares 'neverEmpty: true' beside cardinality '${reference.cardinality}': an edge that holds many records is not never empty. Say cardinality 'one' to declare exactly one, or drop 'neverEmpty'`,
    });
  }
  if (reference.targetTypeIds === undefined) return;
  const members = [...new Set(reference.targetTypeIds)];
  if (members.length < 2) {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['targetTypeIds'],
      message:
        'a target set names at least two distinct types — one type is an ordinary single-target reference, declared by targetTypeId alone',
    });
  }
  if (!members.includes(reference.targetTypeId)) {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['targetTypeIds'],
      message: `the target set must contain targetTypeId ('${reference.targetTypeId}') — it is the member every consumer that reads only the single field will name`,
    });
  }
});

export const schemaReferenceDescriptorSchema = z.preprocess(refuseRetiredReferenceKeys, referenceDescriptorFieldsSchema);

export type SchemaReferenceDescriptor = z.infer<typeof schemaReferenceDescriptorSchema>;

/**
 * THE landing set of a reference — one entry for a single-target reference,
 * several for a polymorphic one, de-duplicated and in declaration order.
 *
 * One derivation, so no consumer has to remember that the single field and the
 * set are the same fact spelled two ways.
 */
export function referenceTargetTypeIds(
  reference: Pick<SchemaReferenceDescriptor, 'targetTypeId' | 'targetTypeIds'>,
): string[] {
  return reference.targetTypeIds === undefined
    ? [reference.targetTypeId]
    : [...new Set(reference.targetTypeIds)];
}

/** What a descriptor says of one refusal (the shape `refusals` takes). */
const describedRefusalSchema = z.object({
  kind: z.string(),
  description: z.string().optional(),
  fields: z.record(z.string(), z.object({ kind: z.string(), cardinality: z.enum(['one', 'many']).optional() })).optional(),
});
export type DescribedRefusal = z.infer<typeof describedRefusalSchema>;

/** A descriptor's `refusals` as the list they are: the shape checked, where
 *  the descriptor's schema judged them in `refusalFaults`' words. Throws on a
 *  value the descriptor's schema had already refused. */
export function describedRefusalsOf(refusals: unknown): readonly DescribedRefusal[] {
  return z.array(describedRefusalSchema).optional().parse(refusals) ?? [];
}

const REFUSAL_FIELD_KINDS: Record<string, SchemaFieldType> = {
  string: 'text',
  number: 'number',
  boolean: 'boolean',
  date: 'date',
  datetime: 'datetime',
};

/** A refusal field as the catalog types it: text, number, boolean, date or
 *  datetime, or a list of one; `undefined` for any other kind. */
export function refusalFieldType(field: { kind: string; cardinality?: 'one' | 'many' }): SchemaFieldType | undefined {
  const scalar = Object.hasOwn(REFUSAL_FIELD_KINDS, field.kind) ? REFUSAL_FIELD_KINDS[field.kind] : undefined;
  if (scalar === undefined) return undefined;
  return field.cardinality === 'many' ? { kind: 'list', of: scalar } : scalar;
}

function spellRefusalFieldType(type: SchemaFieldType): string {
  return typeof type === 'string' ? type : type.kind === 'list' ? `a list of ${spellRefusalFieldType(type.of)}` : type.kind;
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value);

/** What a value is, in a fault's words: what was written, never a name for
 *  its absence (listen-fire's `written_as` says the same). */
function writtenAs(value: unknown): string {
  if (value === undefined) return 'nothing';
  if (value === null) return 'null';
  if (typeof value === 'number') return 'a number';
  if (typeof value === 'string') return `'${value}'`;
  if (typeof value === 'boolean') return String(value);
  return Array.isArray(value) ? 'a list' : 'an object';
}

/**
 * What a descriptor's `refusals` may not be, one text for each fault, every
 * fault reported (listen-fire's describe judges the same value in the same
 * words, held equal by refusal_descriptor.cases.json): anything but a list of
 * objects, a kind that is not text or is empty or declared twice, a
 * description or `fields` that is not what it should be, a field named `Kind`
 * or `Message` (every refusal already carries both), a field that is not
 * `{ kind, cardinality? }` of a kind and a cardinality a refusal can carry, two
 * kinds that give one field name two types (a handler that names both reads
 * the field as one type). An empty list declares nothing.
 */
export function refusalFaults(typeName: string, refusals: unknown): string[] {
  const faults: string[] = [];
  if (refusals === undefined) return faults;
  if (!Array.isArray(refusals)) {
    faults.push(`'${typeName}' refusals is ${writtenAs(refusals)}: declare a list of refusals, each { kind, fields }`);
    return faults;
  }
  const kinds = new Set<string>();
  const typeOfField = new Map<string, { kind: string; type: string }>();
  for (const refusal of refusals) {
    if (!isRecord(refusal)) {
      faults.push(`'${typeName}' declares a refusal that is ${writtenAs(refusal)}: write each refusal as { kind, fields }`);
      continue;
    }
    const { kind, description, fields } = refusal;
    if (typeof kind !== 'string') {
      faults.push(`'${typeName}' declares a refusal whose kind is ${writtenAs(kind)}: name each refusal by the kind a program handles it as`);
      continue;
    }
    if (kind === '') {
      faults.push(`'${typeName}' declares a refusal with no kind: name each refusal by the kind a program handles it as`);
      continue;
    }
    const at = `'${typeName}' refusal '${kind}'`;
    if (kinds.has(kind)) {
      faults.push(`${at} is declared twice: one kind, one meaning`);
      continue;
    }
    kinds.add(kind);
    if (description !== undefined && typeof description !== 'string') {
      faults.push(`${at} has a description that is ${writtenAs(description)}: a description is text`);
    }
    if (fields === undefined) continue;
    if (!isRecord(fields)) {
      faults.push(`${at} has fields that are ${writtenAs(fields)}: name each field as { name: { kind } }`);
      continue;
    }
    for (const [name, field] of Object.entries(fields)) {
      if (name === 'Kind' || name === 'Message') {
        faults.push(`${at} has a field named '${name}': every refusal already carries a Kind and a Message, so name the field otherwise`);
        continue;
      }
      if (!isRecord(field)) {
        faults.push(`${at} field '${name}' is ${writtenAs(field)}: a refusal field is { kind, cardinality? }`);
        continue;
      }
      const { cardinality } = field;
      const cardinalityFault = cardinality !== undefined && cardinality !== 'one' && cardinality !== 'many';
      const type = typeof field.kind === 'string' ? refusalFieldType({ kind: field.kind, cardinality: cardinality === 'many' ? 'many' : 'one' }) : undefined;
      if (type === undefined) {
        faults.push(`${at} field '${name}' is of kind ${writtenAs(field.kind)}: a refusal field is text (string), number, boolean, date or datetime, or a list of one of them`);
      }
      if (cardinalityFault) faults.push(`${at} field '${name}' has cardinality ${writtenAs(cardinality)}: a refusal field is 'one' or 'many'`);
      if (type === undefined || cardinalityFault) continue;
      const spelled = spellRefusalFieldType(type);
      const earlier = typeOfField.get(name);
      if (earlier === undefined) typeOfField.set(name, { kind, type: spelled });
      else if (earlier.type !== spelled) {
        faults.push(`'${typeName}' refusals '${earlier.kind}' and '${kind}' both have a field '${name}', of ${earlier.type} and of ${spelled}: give the field one type, or name them apart`);
      }
    }
  }
  return faults;
}

export const schemaTypeDescriptorSchema = z.object({
  typeId: z.string(),
  displayName: z.string(),
  /** Optional human description of the node type, surfaced by the editor's
   *  caret hints. Adapters MAY supply one; KG types carry the ontology's
   *  `description`. Omitted when the adapter has nothing to say. */
  description: z.string().optional(),
  /**
   * Adapter-internal id for this type, when it differs from `typeId`.
   * Filter literals at runtime compare against this value (e.g. an Attio
   * webhook payload's `id.object_id` is the object UUID). The editor
   * uses this to populate enum completions for discriminator fields
   * while displaying friendly names. Adapters with synthetic types
   * (knowledge-graph) can leave it undefined.
   */
  externalId: z.string().optional(),
  /**
   * Optional label format for action nodes targeting this type. Used
   * by the canvas / RHS panel to show a per-instance name beyond the
   * type's display name (e.g. List Entry actions show "List Entry —
   * Hot Leads" by interpolating against `adapterConfig`).
   *
   * Syntax: `{key}` placeholders against the action's `adapterConfig`.
   * Unresolved placeholders fall back to the raw value. When omitted,
   * the editor uses `displayName` alone — the right answer for
   * per-object types like `attio:companies` whose typeId already
   * encodes the instance.
   */
  labelTemplate: z.string().optional(),
  /**
   * How an action of this type is configured. Most types are
   * `self-configured` — the action's own `adapterConfig` carries the
   * identifiers needed to write it. Some attached types (Notes,
   * Tasks, Comments) are `inherits-parent-config` — they pick up
   * identifiers (parent record id, etc.) from the enclosing parent
   * action at runtime. Editor uses this to decide which adapterConfig
   * surface a field-mapping read against.
   *
   * Replaces the v3-derived `selfConfigTypes` hardcode in the editor.
   * Default: `self-configured`.
   */
  scope: z.enum(['self-configured', 'inherits-parent-config']).optional(),
  /**
   * When true, the type's `fields` are NOT populated in the descriptor
   * payload — callers fetch them on demand via `Adapter.describeType`
   * (and the matching `getTypeDetails` tRPC endpoint). Used for types
   * whose attribute set is per-instance and expensive to fetch
   * upfront — e.g. Attio per-list synthetic types whose entry
   * attributes vary list-by-list. References still appear inline so
   * the picker / canvas can render the type's edges without the extra
   * round-trip.
   *
   * Default: false (fields are inline in the descriptor).
   */
  lazyFields: z.boolean().optional(),
  fields: z.array(schemaFieldDescriptorSchema),
  references: z.array(schemaReferenceDescriptorSchema),
  /**
   * Native uniqueness rules the target system itself treats as
   * identifying (e.g. KG `node_type.uniqueness_constraints`, Attio
   * `is_unique` attributes). The engine unions these with any
   * author-defined TG-level constraints on the action node before
   * driving entity resolution. Optional — adapters with no native
   * identity model leave it unset (treated as []).
   */
  uniquenessConstraints: uniquenessConstraintsSchema.optional(),
  /**
   * Whether this adapter resolves identity by SIMILARITY (not just
   * equality) when a uniqueness component is marked fuzzy — the KG's
   * pg_trgm search, Attio's `$contains`. Surfaces close candidates for
   * the engine to arbitrate. Gates the movement-language `FUZZY`
   * modifier: an author may only mark a `unique by` component fuzzy
   * where the target honestly supports it. Default unset/false ⇒
   * exact-only, FUZZY rejected at author time. `true` ⇒ every field; a list
   * of field ids ⇒ only those (Valuations: the names its search covers).
   */
  supportsFuzzyResolution: z.union([z.boolean(), z.array(z.string()).nonempty()]).optional(),
  /**
   * Whether a movement may author `unique by` on this type. Default
   * (unset) ⇒ yes. `false` ⇒ the adapter decides record identity itself
   * and does not accept author-defined uniqueness — its native matching
   * IS the identity model and a movement can't meaningfully configure it
   * (Affinity: org by domain/name, person by email, with a
   * workspace-vs-global nuance the engine can't express). The checker
   * rejects `unique by` on such a type instead of silently ignoring it.
   */
  uniquenessAuthorable: z.boolean().optional(),
  /**
   * Whether a record of this type can be DELETED through the adapter's
   * `deleteRecord` — a promise per type, like a field's `writable`. Default
   * (unset) ⇒ no: an adapter declares it on exactly the types its
   * `deleteRecord` removes (Attio objects, but not its notes; Evertrace
   * searches, lists and list entries, but not its signals). The checker refuses
   * `delete x` where `x`'s type does not declare it.
   */
  deletable: z.boolean().optional(),
  /**
   * The ways the system may refuse a write of this type, each by a `kind` a
   * program handles it as (`LegalHold`) and the fields it says of the
   * refusal. A field's `kind` is text (`string`), `number`, `boolean`, `date`
   * or `datetime`; `cardinality: 'many'` makes it a list of one. Absent ⇒ the
   * type declares none, and a refused write fails the run as it always did.
   * Read whole, so a fault comes in `refusalFaults`' words, the same as
   * listen-fire's: a descriptor that fails it never leaves the parse. Typed
   * by `describedRefusalsOf`, which checks the shape again.
   */
  refusals: z.unknown().optional(),
  /**
   * This type's write body is a DISCRIMINATED UNION: the LITERAL value of one
   * required field (`discriminant`) selects which variant of the write shape
   * applies (the write-side dual of read narrowing — a create NAMES its
   * target). `variantTypes` maps each discriminant literal to the type whose
   * write shape is that variant, by its id (`typeId`) or by the NAME it shows
   * (`displayName`): an entry's id is read as that entry first; a name two
   * types show builds no variant, with a note — for Attio lists, each list
   * name maps to its own per-list type. The host projection
   * composes each variant by merging the named variant type's write shape onto
   * this type's own (so the discriminant field + common fields ride every
   * variant), and emits a `discriminated` block on the resulting
   * `WritableRootSchema` for the checker.
   *
   * The discriminant field itself must appear in `fields` as a REQUIRED enum
   * (a typo is `MOV_ENUM_UNKNOWN_VALUE`, a missing value the required-field
   * error). Keep its `enumValues` and `variantTypes` keys drawn from the SAME
   * source, or a literal could enum-check-pass but variant-select-fail.
   *
   */
  discriminatedWrite: z
    .object({
      discriminant: z.string(),
      variantTypes: z.record(z.string(), z.string()),
    })
    .optional(),
  /**
   * This type's writable surface is an UNTAGGED union of write shapes: a write
   * body must be assignable to at least one `variant`. What TypeScript would
   * model as `{ Message?: string; File?: File } | { Message?: string; Blocks?:
   * Json }` — a Slack message is a file post OR an interactive post, and no
   * discriminant field selects between them, because inventing one would be
   * nominal typing smuggled into a structural union.
   *
   * `fields` are field IDS (`SchemaFieldDescriptor.fieldId`), not display
   * names — the descriptor speaks its own identifiers and the projection maps
   * them onto the surface names the checker sees.
   *
   * Two schema rules keep a variant list from lying about the surface:
   *
   *   - at least TWO variants — one variant is not a union, it is the shape,
   *     and every field of it would then simply be writable;
   *   - EVERY writable field appears in at least one variant — a field left out
   *     of every variant would be advertised as writable and then rejected by
   *     the union check, which is a silent orphan rather than a type.
   *
   * MUTUALLY EXCLUSIVE with `discriminatedWrite`: one says a literal SELECTS
   * the shape, the other says the shape is inferred from what the body sets.
   * Composed, the semantics would be undefined (which layer decides the
   * variant?), so declaring both is a loud schema error.
   *
   * SCOPE: subset-of-a-variant only. No per-variant requiredness (requiredness
   * stays orthogonal — `SchemaFieldDescriptor.required` means the same thing it
   * always did) and no narrowing consequences.
   *
   */
  writeUnion: z
    .object({
      variants: z
        .array(
          z.object({
            /** Author-facing name of this write shape — "a file post". It is
             *  COMPARED by nobody and PARSED by nobody; it exists so the
             *  checker's error can name the shapes an author must choose
             *  between. */
            name: z.string(),
            /** Field IDS this shape accepts. */
            fields: z.array(z.string()).min(1),
          }),
        )
        .min(2),
    })
    .optional(),
}).superRefine((type, ctx) => {
  for (const message of refusalFaults(type.typeId, type.refusals)) {
    ctx.addIssue({ code: z.ZodIssueCode.custom, path: ['refusals'], message });
  }
  const union = type.writeUnion;
  if (union === undefined) return;
  if (type.discriminatedWrite !== undefined) {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['writeUnion'],
      message:
        "writeUnion and discriminatedWrite can't both be declared on one type — a discriminated write selects its shape from a literal, an untagged union infers it from the body, and composed there is no answer to which one decides the variant",
    });
  }
  const writableIds = new Set(type.fields.filter((f) => f.writable).map((f) => f.fieldId));
  const names = new Set<string>();
  for (const [index, variant] of union.variants.entries()) {
    if (names.has(variant.name)) {
      ctx.addIssue({
        code: z.ZodIssueCode.custom,
        path: ['writeUnion', 'variants', index, 'name'],
        message: `two write variants are both named '${variant.name}' — the name is what the checker's error offers an author to choose between, so it has to tell them apart`,
      });
    }
    names.add(variant.name);
    for (const fieldId of variant.fields) {
      if (writableIds.has(fieldId)) continue;
      const known = type.fields.find((f) => f.fieldId === fieldId);
      ctx.addIssue({
        code: z.ZodIssueCode.custom,
        path: ['writeUnion', 'variants', index, 'fields'],
        message:
          known === undefined
            ? `write variant '${variant.name}' names field '${fieldId}', which this type does not declare`
            : `write variant '${variant.name}' names field '${fieldId}', which is not writable — a write shape can only be made of fields a write can set`,
      });
    }
  }
  const claimed = new Set(union.variants.flatMap((v) => v.fields));
  for (const fieldId of writableIds) {
    if (claimed.has(fieldId)) continue;
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['writeUnion'],
      message: `writable field '${fieldId}' appears in no write variant — the union would advertise it as writable and then reject every body that sets it. Add it to the variants it belongs to (or drop its writable flag)`,
    });
  }
});

export type SchemaTypeDescriptor = z.infer<typeof schemaTypeDescriptorSchema>;

/**
 * The refusal of a reference whose `identity` or `version` names a field its
 * landing does not declare (listen-fire's describe says the same). A landing
 * nobody described is not judged: it declares nothing either way.
 */
export function undeclaredArrivalField(
  reference: SchemaReferenceDescriptor,
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  return arrivalFieldRefusal(reference.name ?? reference.fieldId, reference, referenceTargetTypeIds(reference), descriptors);
}

/** The refusal of `name`'s `identity` or `version` naming a field none of its
 *  `landings` declares: the one text a reference and an entry point share. */
function arrivalFieldRefusal(
  name: string,
  declared: { identity?: string; version?: string },
  landings: readonly string[],
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  for (const role of ['identity', 'version'] as const) {
    const field = declared[role];
    if (field === undefined) continue;
    const refusal = undeclaredLandingField(landings, descriptors, field, (landing, has) =>
      `'${name}' names '${field}' as its ${role}, a field its landing '${landing}' does not declare (it declares: ${has})`);
    if (refusal !== undefined) return refusal;
  }
  return undefined;
}

/** One step of a `literalsFrom` path: a write field, and whether the path goes
 *  on into each entry of the list it holds (`[]`). */
export interface WriteStep {
  field: string;
  each: boolean;
}

/**
 * A `literalsFrom` path, `Field("[]")?("." Field("[]")?)*`, a field being any
 * text without `.`, `[` or `]` that is not blank. The checker reads the same
 * grammar (movement-checker `parse_write_path`) and refuses in the same words;
 * a shared case file (`__test__/write_paths.cases.json`) holds the two equal.
 */
export function parseWritePath(text: string): { steps: WriteStep[] } | { refused: string } {
  const steps: WriteStep[] = [];
  for (const part of text.split('.')) {
    const each = part.endsWith('[]');
    const field = each ? part.slice(0, -2) : part;
    if (field.trim() === '') {
      return { refused: `'${text}' has an empty field name: a path is fields joined by '.', each optionally followed by '[]'` };
    }
    if (/[[\]]/.test(field)) {
      return { refused: `'${text}' has a stray bracket in '${part}': only '[]' may follow a field, before the next '.'` };
    }
    steps.push({ field, each });
  }
  return { steps };
}

/**
 * Why a reference's `literalsFrom` cannot type what it says, or `undefined`:
 * a `from` path that does not parse, an `at` naming no field of the landing,
 * a landing of more than one type on the way, or a field that is not a single
 * text field (a write's literals are text). A landing nobody described is not
 * judged. listen-fire's describe refuses in the same words
 * (crates/lf `unreadable_literals_from`).
 */
export function unreadableLiteralsFrom(
  reference: SchemaReferenceDescriptor,
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  const declared = reference.literalsFrom ?? [];
  if (declared.length === 0) return undefined;
  const name = reference.name ?? reference.fieldId;
  const oneLanding = (edge: string, ref: Pick<SchemaReferenceDescriptor, 'targetTypeId' | 'targetTypeIds'>) => {
    const landings = referenceTargetTypeIds(ref);
    if (landings.length === 1) return { landing: landings[0] };
    const named = landings.map((id) => descriptors.get(id)?.displayName ?? id).join(', ');
    return {
      refused: `'${name}' declares literalsFrom, but '${edge}' lands on more than one type (${named}): a field typed by a write's literals needs one landing`,
    };
  };
  const first = oneLanding(name, reference);
  if ('refused' in first) return first.refused;
  entries: for (const entry of declared) {
    const path = parseWritePath(entry.from);
    if ('refused' in path) return `'${name}' declares a literalsFrom path that cannot be read: ${path.refused}`;
    const field = entry.at[entry.at.length - 1];
    const spelled = entry.at.join('.');
    let landingId = first.landing;
    for (const hop of entry.at.slice(0, -1)) {
      const landing = descriptors.get(landingId);
      if (landing === undefined) continue entries;
      const next = landing.references.find((r) => (r.name ?? r.fieldId) === hop);
      if (next === undefined) {
        const has = landing.references.map((r) => r.name ?? r.fieldId);
        return `'${name}' declares literalsFrom at '${spelled}', but its landing '${landing.displayName}' has no reference '${hop}' (it has: ${has.length === 0 ? 'nothing' : has.join(', ')})`;
      }
      const stepped = oneLanding(hop, next);
      if ('refused' in stepped) return stepped.refused;
      landingId = stepped.landing;
    }
    const landing = descriptors.get(landingId);
    if (landing === undefined) continue;
    const found = landing.fields.find((f) => f.displayName === field);
    if (found === undefined) {
      const fields = landing.fields.map((f) => f.displayName);
      return `'${name}' declares literalsFrom at '${spelled}', a field its landing '${landing.displayName}' does not declare (it declares: ${fields.length === 0 ? 'nothing' : fields.join(', ')})`;
    }
    if (found.kind !== 'string' || found.cardinality === 'many') {
      return `'${name}' declares literalsFrom at '${spelled}', but '${field}' on '${landing.displayName}' is not a single text field: a write's text literals type only text`;
    }
  }
  return undefined;
}

/**
 * Why a reference's `answerShapeFrom` cannot type what it says, or
 * `undefined`: it names no field of the type it hangs off (`owner`), or one
 * that is not a single writable `json` field (the engine sends the node's
 * fields as json), or the reference lands on more than one type. listen-fire's
 * describe refuses in the same words (crates/lf `unreadable_answer_shape_from`).
 */
export function unreadableAnswerShapeFrom(
  reference: SchemaReferenceDescriptor,
  owner: SchemaTypeDescriptor,
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  const field = reference.answerShapeFrom;
  if (field === undefined) return undefined;
  const name = reference.name ?? reference.fieldId;
  const landings = referenceTargetTypeIds(reference);
  if (landings.length !== 1) {
    const named = landings.map((id) => descriptors.get(id)?.displayName ?? id).join(', ');
    return `'${name}' takes its answer's shape from '${field}', but it lands on more than one type (${named}): a shape gives one landing its fields`;
  }
  const found = owner.fields.find((f) => f.displayName === field);
  if (found === undefined) {
    const fields = owner.fields.map((f) => f.displayName);
    return `'${name}' takes its answer's shape from '${field}', a field '${owner.displayName}' does not declare (it declares: ${fields.length === 0 ? 'nothing' : fields.join(', ')})`;
  }
  if (found.kind !== 'json' || found.cardinality === 'many' || !found.writable) {
    return `'${name}' takes its answer's shape from '${field}', but '${field}' on '${owner.displayName}' is not a single writable json field: the write names a node there, and the module receives its fields as json`;
  }
  return undefined;
}

const schemaDescriptorSchema = z.object({
  adapterType: z.string(),
  types: z.array(schemaTypeDescriptorSchema),
});

export type SchemaDescriptor = z.infer<typeof schemaDescriptorSchema>;

/**
 * Lightweight entry-point descriptor — what the editor's "Add action"
 * picker shows in root mode. Just enough to pick a starting type;
 * full fields/references come from `describe(typeId)` once the user
 * has selected one. Adapters publish entry points cheaply (no
 * per-type API calls) so the picker is responsive.
 */
export const schemaEntryPointSchema = z.preprocess(refuseRetiredEntryPointKeys, z.object({
  typeId: z.string(),
  displayName: z.string(),
  /** Optional human description of the node type — same semantics as on
   *  `schemaTypeDescriptorSchema`. Surfaced by the editor's caret hints. */
  description: z.string().optional(),
  /** Adapter-internal id when distinct from typeId (e.g. an Attio
   *  object UUID for `id.object_id` enum completions). */
  externalId: z.string().optional(),
  /** Self-configured vs inherits-parent-config — same semantics as
   *  on `SchemaTypeDescriptor`. Drives editor surface choices. */
  scope: z.enum(['self-configured', 'inherits-parent-config']).optional(),
  /** Per-instance label template (when the type's display name needs
   *  parameterising against `adapterConfig`). */
  labelTemplate: z.string().optional(),
  /** Whether an action can WRITE this type (creates a record). The
   *  picker uses this to filter "Add action" options to writable
   *  entry points only. Most types are writable; webhook-event /
   *  read-only meta types are not. */
  writable: z.boolean(),
  /** Whether the source-side picker should offer this type as a
   *  starting point for reads / traversals. Symmetric counterpart to
   *  `writable`: a write-only target adapter publishes its entries
   *  with `readable: false` so the source picker filters them out
   *  before the engine ever calls `getFieldValue` against them. */
  readable: z.boolean(),
  /**
   * The NATURAL name of the meta-root COLLECTION edge that fans out to
   * records of this type — the edge an author writes after the constructed
   * instance (`granola-[m:meetings]-> …`). Defaults to the type's own
   * `displayName` (the common case: one entry point ⇒ one same-named
   * collection). Declare it only to give the collection a name distinct
   * from the position type — e.g. Granola's `Meeting Note` records are
   * pulled through a `meetings` collection so a movement traverses past
   * meetings without renaming the record type the poll source also fires.
   * The projection (`instanceSchemaFromDescriptors`) keys `collections`
   * by this; the adapter's `getRelated(meta, <collectionName>)` resolves it.
   */
  collectionName: z.string().optional(),
  /**
   * The module announces arrivals on this entry's root collection, as a
   * reference's `listenable` says of its edge: a listen can start at the
   * instance (`cron-[t:Ticks WHERE …]->`). The collection exists whether or
   * not the entry is `readable`; `readable: false` says it cannot be listed.
   */
  listenable: z.boolean().optional(),
  cursor: z.boolean().optional(),
  identity: z.string().optional(),
  version: z.string().optional(),
  /** What the module can do across its root collection, as a reference's
   *  `capability` says of its edge (`{ filter: 'native' }`: it takes the
   *  filters its fields' `filterOperators` name). A root descriptor's word on
   *  the collection wins. */
  capability: edgeCapabilitySchema.optional(),
  /** About how many records the root collection holds in a connected
   *  account, as a rough order of magnitude. The checker warns on a walk that
   *  reads all of a collection of 10,000 or more, or of one that states none. */
  expectedRecords: z.number().int().nonnegative().optional(),
  ...listeningDeclarationShape,
}));

export type SchemaEntryPoint = z.infer<typeof schemaEntryPointSchema>;

/** What declares how it is listened to: a reference of the type `owner` (a
 *  type id), or an entry point, whose root collection hangs off the
 *  instance itself. */
export type ListeningDeclarant = { reference: SchemaReferenceDescriptor; owner: string } | { entry: SchemaEntryPoint };

/** An edge into a type: its name, and the type it hangs off (none for the instance). */
interface EdgeInto {
  edge: string;
  from: string | undefined;
}

/**
 * The refusal of what a reference or entry point declares about listening to
 * it that cannot mean what it says (listen-fire's describe says the same): an
 * unknown delivery, a polled edge with no interval, an unbounded one with
 * nothing to narrow it by, a field or hop named that is not there, a
 * `membersChange` that is neither pushed nor relisted on a clock.
 * Every number declared is a default lf.yaml overrides, so the module must
 * state it. A landing nobody described is not judged.
 */
export function unreadableListening(
  declarant: ListeningDeclarant,
  entries: readonly SchemaEntryPoint[],
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  const declared = 'entry' in declarant ? declarant.entry : declarant.reference;
  const name = 'entry' in declarant ? collectionNameOf(declarant.entry) : declarant.reference.name ?? declarant.reference.fieldId;
  const landings = 'entry' in declarant ? [declarant.entry.typeId] : referenceTargetTypeIds(declarant.reference);
  if ('entry' in declarant) {
    const arrival = arrivalFieldRefusal(name, declarant.entry, landings, descriptors);
    if (arrival !== undefined) return arrival;
  }
  const delivery: unknown = declared.delivery;
  if (delivery !== undefined && delivery !== 'connection' && delivery !== 'scope' && delivery !== 'polled') {
    return `'${name}' declares delivery ${JSON.stringify(delivery)}, which is none of 'connection', 'scope' or 'polled'`;
  }
  if ('entry' in declarant && delivery === 'scope') {
    return `'${name}' declares 'delivery: scope', and '${name}' is a root collection: nothing comes before it to scope a subscription by`;
  }
  const pollEvery: unknown = declared.pollEverySeconds;
  if (pollEvery !== undefined && !wholeSeconds(pollEvery)) {
    return `'${name}' declares 'pollEverySeconds: ${JSON.stringify(pollEvery)}': expected a positive whole number of seconds`;
  }
  const polled = delivery === 'polled';
  if (polled && declared.pollEverySeconds === undefined) {
    return `'${name}' declares 'delivery: polled' but no 'pollEverySeconds': state how often the module polls it`;
  }
  if (!polled && declared.pollEverySeconds !== undefined) {
    return `'${name}' declares 'pollEverySeconds' but not 'delivery: polled': only a polled edge is polled`;
  }
  const boundedBy = declared.boundedBy ?? [];
  if (declared.bounded === false) {
    if (boundedBy.length === 0) {
      return `'${name}' declares 'bounded: false' but no 'boundedBy': name the fields a listen narrows it by`;
    }
  } else if (declared.boundedBy !== undefined) {
    return `'${name}' declares 'boundedBy' but not 'bounded: false': only an unbounded edge is narrowed by it`;
  }
  for (const field of boundedBy) {
    const refusal = undeclaredLandingField(landings, descriptors, field, (landing, has) =>
      `'${name}' names '${field}' in its boundedBy, a field its landing '${landing}' does not declare (it declares: ${has})`);
    if (refusal !== undefined) return refusal;
  }
  const carried = unreadableCarries(name, 'entry' in declarant ? undefined : declarant.owner, declared.carries ?? [], entries, descriptors);
  if (carried !== undefined) return carried;
  const scoped = unreadableScopedBy(name, declarant, entries, descriptors);
  if (scoped !== undefined) return scoped;
  return membersChangeRefusal(name, declared);
}

function wholeSeconds(value: unknown): boolean {
  return typeof value === 'number' && Number.isInteger(value) && value > 0;
}

/** Why a hop's `membersChange` cannot say how a listen learns its members
 *  changed (listen-fire's describe says the same). */
function membersChangeRefusal(name: string, declared: { membersChange?: unknown; listenable?: boolean }): string | undefined {
  const change = declared.membersChange;
  if (change === undefined) return undefined;
  if (change === 'pushed') {
    return declared.listenable === true
      ? undefined
      : `'${name}' declares 'membersChange: pushed' but not 'listenable: true': the module reports its members' changes as arrivals on '${name}' itself, so it must announce them`;
  }
  const relisted = typeof change === 'object' && change !== null && !Array.isArray(change) && Object.keys(change).length === 1 ? Reflect.get(change, 'relistEverySeconds') : undefined;
  if (relisted === undefined) return `'${name}' declares membersChange ${JSON.stringify(change)}: expected 'pushed' or { relistEverySeconds: <seconds> }`;
  return wholeSeconds(relisted) ? undefined : `'${name}' declares 'membersChange: { relistEverySeconds: ${JSON.stringify(relisted)} }': expected a positive whole number of seconds`;
}

function collectionNameOf(entry: SchemaEntryPoint): string {
  return entry.collectionName ?? entry.displayName;
}

/** `refusal(landing, what it declares)` when a landing somebody described has no field `field`. */
function undeclaredLandingField(
  landings: readonly string[],
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
  field: string,
  refusal: (landing: string, declares: string) => string,
): string | undefined {
  for (const typeId of landings) {
    const landing = descriptors.get(typeId);
    if (landing === undefined) continue;
    const declared = landing.fields.map((f) => f.displayName);
    if (!declared.includes(field)) return refusal(landing.displayName, declared.length === 0 ? 'nothing' : declared.join(', '));
  }
  return undefined;
}

/** Each type's edges in, by its type id, each with the type it hangs off
 *  (none for the instance): the references first in the descriptors' order,
 *  then the root collections. */
function edgesInto(entries: readonly SchemaEntryPoint[], descriptors: ReadonlyMap<string, SchemaTypeDescriptor>): Map<string, EdgeInto[]> {
  const into = new Map<string, EdgeInto[]>();
  const add = (typeId: string, edge: EdgeInto) => into.set(typeId, [...(into.get(typeId) ?? []), edge]);
  for (const [from, descriptor] of descriptors) {
    for (const reference of descriptor.references) {
      for (const target of referenceTargetTypeIds(reference)) add(target, { edge: reference.name ?? reference.fieldId, from });
    }
  }
  for (const entry of entries) {
    if (entry.readable || entry.writable || entry.listenable === true) add(entry.typeId, { edge: collectionNameOf(entry), from: undefined });
  }
  return into;
}

/** `scopedBy` names an earlier hop that comes before the edge on every path
 *  to it from the instance, and only an edge subscribed per scope is scoped
 *  by one: the host subscribes once per record that hop lands on. A type no
 *  root collection reaches is not judged. */
function unreadableScopedBy(
  name: string,
  declarant: ListeningDeclarant,
  entries: readonly SchemaEntryPoint[],
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  const declared = 'entry' in declarant ? declarant.entry : declarant.reference;
  const scopedBy = declared.scopedBy;
  if (scopedBy === undefined) return undefined;
  if ('entry' in declarant) {
    return `'${name}' declares 'scopedBy', and '${name}' is a root collection: nothing comes before it to scope a subscription by`;
  }
  if (declared.delivery !== 'scope') {
    return `'${name}' declares 'scopedBy' but not 'delivery: scope': only an edge subscribed per scope is scoped by an earlier hop`;
  }
  const into = edgesInto(entries, descriptors);
  const seen = new Set<string>();
  // A path from the instance to the edge that no hop named `scopedBy` is on,
  // innermost hop first.
  const unscoped = (at: string, path: string[]): string[] | undefined => {
    if (seen.has(at)) return undefined;
    seen.add(at);
    for (const { edge, from } of into.get(at) ?? []) {
      if (edge === scopedBy) continue;
      const found = from === undefined ? [...path, edge] : unscoped(from, [...path, edge]);
      if (found !== undefined) return found;
    }
    return undefined;
  };
  const path = unscoped(declarant.owner, []);
  if (path === undefined) return undefined;
  return `'${name}' declares 'scopedBy: ${scopedBy}', but the path ${[...path.reverse(), name].join(' → ')} comes through no '${scopedBy}': it must come before '${name}' on every path to it`;
}

/** `types`, then each type an edge into one of them hangs off, and so on out
 *  to the instance: the types on a path to them. */
function typesBefore(types: readonly string[], into: ReadonlyMap<string, readonly EdgeInto[]>): string[] {
  const before = [...types];
  for (let at = 0; at < before.length; at++) {
    for (const { from } of into.get(before[at]!) ?? []) {
      if (from !== undefined && !before.includes(from)) before.push(from);
    }
  }
  return before;
}

/** `carries` names hops before the declarant, outermost first: read from the
 *  innermost, each must be an edge into the type the one after it hangs off,
 *  or into a type before that one on a path to it. A hop it does not carry
 *  may come between (Slack's reaction carries its channel, not the message
 *  it is on). `owner` is the type the declarant hangs off, none for a root. */
function unreadableCarries(
  name: string,
  owner: string | undefined,
  carries: readonly string[],
  entries: readonly SchemaEntryPoint[],
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  if (carries.length === 0) return undefined;
  const into = edgesInto(entries, descriptors);
  const display = (typeId: string) => descriptors.get(typeId)?.displayName ?? entries.find((e) => e.typeId === typeId)?.displayName ?? typeId;
  let hangsOff = owner === undefined ? [] : [owner];
  let inner = name;
  // An edge on a path to the declarant, named past the root: the hops are
  // written innermost first.
  const onItsPath = new Set(typesBefore(hangsOff, into).flatMap((t) => (into.get(t) ?? []).map((e) => e.edge)));
  for (const hop of [...carries].reverse()) {
    if (hangsOff.length === 0) {
      const order = onItsPath.has(hop) ? `; 'carries' lists hops outermost first, so '${inner}' comes before '${hop}'` : '';
      return `'${name}' says its arrivals carry earlier hops, but 'carries' names '${hop}', and '${inner}' is a root collection: nothing comes before it${order}`;
    }
    const edgesIn = typesBefore(hangsOff, into).flatMap((t) => into.get(t) ?? []);
    const matched = edgesIn.filter((e) => e.edge === hop);
    if (matched.length === 0) {
      const edges = [...new Set(edgesIn.map((e) => e.edge))];
      return `'${name}' says its arrivals carry earlier hops, but 'carries' names '${hop}', which is no edge into ${hangsOff.map((t) => `'${display(t)}'`).join(' or ')} or a record before it (the edges into them: ${edges.length === 0 ? 'none' : edges.join(', ')})`;
    }
    hangsOff = [...new Set(matched.flatMap((e) => (e.from === undefined ? [] : [e.from])))];
    inner = hop;
  }
  return undefined;
}

/**
 * The refusal of a listenable edge name that lands on one record type from
 * more than one record type (listen-fire's describe says the same). An
 * arrival names its edge and the record type it landed on, and the host
 * tells the arrivals on one edge name apart by that record type alone (every
 * Stripe object's `Changes` lands on its own change type), so two of them
 * landing on one record type could not be told apart. A root collection of
 * the same name is not one of them: its arrivals name no key.
 */
export function ambiguousArrivals(entries: readonly SchemaEntryPoint[], descriptors: ReadonlyMap<string, SchemaTypeDescriptor>): string | undefined {
  const display = (typeId: string) => descriptors.get(typeId)?.displayName ?? entries.find((e) => e.typeId === typeId)?.displayName ?? typeId;
  // Each listenable edge name's landings: the record type, and where each edge to it hangs off.
  const landings = new Map<string, Map<string, string[]>>();
  const add = (edge: string, from: string, targets: readonly string[]) => {
    const byTarget = landings.get(edge) ?? new Map<string, string[]>();
    for (const target of targets) byTarget.set(target, [...(byTarget.get(target) ?? []), from]);
    landings.set(edge, byTarget);
  };
  for (const [owner, descriptor] of descriptors) {
    for (const reference of descriptor.references) {
      if (reference.listenable === true) add(reference.name ?? reference.fieldId, `'${display(owner)}'`, referenceTargetTypeIds(reference));
    }
  }
  for (const [edge, byTarget] of landings) {
    for (const [target, froms] of byTarget) {
      if (froms.length < 2) continue;
      return `'${edge}' off ${froms.slice(0, -1).join(', ')} and ${froms[froms.length - 1]}, each landing on '${display(target)}': an arrival names its edge and the record type it landed on, so arrivals on these could not be told apart; land each on its own record type`;
    }
  }
  return undefined;
}

/** Why a key's `absent` cannot be compared as its key compares a value:
 *  on a `type` key, a list on an `eq` key that is not one value, or a value
 *  its `values` do not spell. An `events` key's `absent` naming only events
 *  that choose a mapping (`chooses`, the `byEvent` events) is spent
 *  choosing, never compared. */
function absentRefusal(name: string, key: KeyBecomes, chooses: readonly string[]): string | undefined {
  if (key.absentField !== undefined && key.absent === undefined) return `'listenSettingsBecome' gives '${name}' an 'absentField' but no 'absent' value to compare on it`;
  if (key.absent === undefined) return undefined;
  const texts = typeof key.absent === 'string' ? [key.absent] : key.absent;
  if (name === 'events' && chooses.length > 0 && texts.every((t) => chooses.includes(t))) return undefined;
  if (key.op === 'type') return `'listenSettingsBecome' gives '${name}' an absent value, but a 'type' key compares no field`;
  if ((key.op === 'eq' || key.op === 'neq') && texts.length !== 1) {
    return `'listenSettingsBecome' gives '${name}' ${texts.length} absent values, but ${key.op === 'eq' ? "an 'eq'" : "a 'neq'"} key compares one`;
  }
  const unspelled = key.values === undefined ? undefined : texts.find((t) => !Object.hasOwn(key.values!, t));
  if (unspelled !== undefined) return `'listenSettingsBecome' gives '${name}' the absent value "${unspelled}", which its values do not spell`;
  return undefined;
}

/**
 * The refusal of a module's `listenSettingsBecome` that cannot be the
 * traversal it says (crates/lf schema.rs `unreadable_settings_become` says the
 * same): an alias count that is not one per edge, a key mapped past the path
 * or compared on no field, a `lowercase` on a key that compares no text, an
 * `absent` its key cannot compare, a `fieldChange` past the path or on keys it
 * also maps, a path that starts at no root collection, or an
 * edge its type before it does not have; each `byEvent` mapping is judged the
 * same. A connection positioned at a member
 * stands on the path's first hops, so the path is read from its first edge
 * that is a root collection here. A type nobody described is not judged.
 */
export function unreadableSettingsBecome(
  become: SettingsBecome,
  entries: readonly SchemaEntryPoint[],
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  const chooses = Object.keys(become.byEvent ?? {});
  for (const [mapping, choosing] of [[become, chooses] as const, ...Object.values(become.byEvent ?? {}).map((way) => [way, []] as const)]) {
    const refusal = unreadableMapping(mapping, choosing, entries, descriptors);
    if (refusal !== undefined) return refusal;
  }
  return undefined;
}

function unreadableMapping(
  become: Omit<SettingsBecome, 'byEvent'>,
  chooses: readonly string[],
  entries: readonly SchemaEntryPoint[],
  descriptors: ReadonlyMap<string, SchemaTypeDescriptor>,
): string | undefined {
  const { path } = become;
  if (become.aliases.length !== path.length) {
    return `'listenSettingsBecome' gives ${become.aliases.length} aliases for a path of ${path.length} edges: give one per edge`;
  }
  for (const [name, key] of Object.entries(become.keys)) {
    if (key.hop >= path.length) return `'listenSettingsBecome' maps '${name}' to hop ${key.hop}, past the last of its ${path.length} edges`;
    if (key.op !== 'type' && key.field === undefined) return `'listenSettingsBecome' maps '${name}' by '${key.op}' but names no field to compare`;
    if (key.lowercase === true && key.op === 'type') return `'listenSettingsBecome' gives '${name}' 'lowercase: true', but a 'type' key compares no text`;
    const refusal = absentRefusal(name, key, chooses);
    if (refusal !== undefined) return refusal;
  }
  const change = become.fieldChange;
  if (change !== undefined) {
    if (change.hop >= path.length) return `'listenSettingsBecome' compares 'fieldChange' on hop ${change.hop}, past the last of its ${path.length} edges`;
    const twice = [change.field, change.becomes].find((key) => Object.hasOwn(become.keys, key));
    if (twice !== undefined) return `'listenSettingsBecome' maps '${twice}' as a key and in 'fieldChange': name it in one`;
  }
  for (const each of [path, ...(become.alsoArrivesOn ?? [])]) {
    const refusal = unreadablePath(each, entries, descriptors);
    if (refusal !== undefined) return refusal;
  }
  return undefined;
}

/** A path that starts at no root collection, or names an edge its type
 *  before it does not have. */
function unreadablePath(path: readonly string[], entries: readonly SchemaEntryPoint[], descriptors: ReadonlyMap<string, SchemaTypeDescriptor>): string | undefined {
  const roots = entries.filter((e) => e.readable || e.writable || e.listenable === true);
  const start = path.findIndex((edge) => roots.some((e) => collectionNameOf(e) === edge));
  if (start < 0) {
    const named = roots.map(collectionNameOf);
    return `'listenSettingsBecome' starts nowhere: none of ${path.join(', ')} is a root collection (the root collections: ${named.length === 0 ? 'none' : named.join(', ')})`;
  }
  let at = roots.filter((e) => collectionNameOf(e) === path[start]).map((e) => e.typeId);
  for (let hop = start + 1; hop < path.length; hop++) {
    const edge = path[hop]!;
    const described = at.flatMap((t) => descriptors.get(t) ?? []);
    if (described.length === 0) return undefined;
    const references = described.flatMap((d) => d.references);
    const matched = references.filter((r) => (r.name ?? r.fieldId) === edge);
    if (matched.length === 0) {
      const edges = [...new Set(references.map((r) => r.name ?? r.fieldId))];
      return `'listenSettingsBecome' names '${edge}' after '${path[hop - 1]}', which is no edge off ${described.map((d) => `'${d.displayName}'`).join(' or ')} (its edges: ${edges.length === 0 ? 'none' : edges.join(', ')})`;
    }
    at = [...new Set(matched.flatMap(referenceTargetTypeIds))];
  }
  return undefined;
}

// ── Position: a typed node in the source graph ─────────────────────────────
// A position is a node with a type (null/abstract until narrowed) carrying
// EITHER a stable external identity OR its data inline. The seven-kind
// `SourcePosition` union it replaces conflated three orthogonal facts
// (identity stability, type knownness, provenance) into one discriminator
// and forced every adapter to repeat a dual-kind read guard. Edges are
// first-class and handled separately (RelatedResult.edgeId / parentLink
// today; `arrivalEdge` in landing B).
//
// landing A

// `PositionIdentity`, `Position`, `SourcePosition` and `EphemeralOriginRef`
// are the contract's (`engine-contracts`).
export type { EphemeralOriginRef, Position, PositionIdentity, SourcePosition };


/** A position materialised by an `#extract` / `#transform` step. Carries
 *  per-field provenance keyed by the ephemeral's `data` field name — the
 *  extraction quote that justified each value — so it travels with the value
 *  to the write (3b §3.3/§3.4) rather than via a post-write evidence pass. */
export type EphemeralNode = Position & {
  originRef: EphemeralOriginRef;
  evidence?: Record<string, FieldEvidence>;
  /** Source material the bundle that produced this node was extracted from
   *  (`4d_resources.md`). The whole record derives from these resources, so
   *  they are node-level provenance — seeded onto the action's `ResourceSink`
   *  at `buildActionPlan` and persisted via `WriteInput.resources`. Stamped by
   *  `rebind` from `bundle.resources`. */
  resources?: Resource[];
};

/** True when the position was produced by an extraction/transform step. */
export function isEphemeralPosition(p: Position): p is EphemeralNode {
  return p.originRef !== undefined;
}

// ── Position constructors ──────────────────────────────────────────────────
// Route all position construction through these so the stable/unstable
// shape and the meta convention live in one place (and the adapter
// conversions become mechanical). See 4_implementation.md.

/** A stable external record: durable `recordId`, optional materialised `data`.
 *  `recordType` is the stamp: the contract is the type id the schema gives
 *  the record's type. A module not yet released again still stamps the
 *  display name, which the kit resolves when one type shows it. */
export function makeStablePosition(input: {
  adapterType: string;
  recordType: string | null;
  recordId: string;
  data?: unknown;
}): Position {
  return {
    adapterType: input.adapterType,
    recordType: input.recordType,
    identity: { kind: 'stable', recordId: input.recordId, data: input.data },
  };
}

/** An unstable node: content carried inline. Inbound payloads, etc.
 *  `recordType` is the type id by the contract, as for a stable position. */
export function makeUnstablePosition(input: {
  adapterType: string;
  recordType: string | null;
  data: unknown;
}): Position {
  return {
    adapterType: input.adapterType,
    recordType: input.recordType,
    identity: { kind: 'unstable', data: input.data },
  };
}

/** The schema root of an adapter — `recordType: 'meta'`, no data. */
export const META_RECORD_TYPE = 'meta';
export function makeMetaPosition(adapterType: string): Position {
  return {
    adapterType,
    recordType: META_RECORD_TYPE,
    identity: { kind: 'unstable', data: undefined },
  };
}

/**
 * A synthetic node produced by an `#extract` / `#transform` step. Synthetic
 * source-side nodes use the `'synthetic'` adapterType sentinel (they aren't
 * served by a real adapter; the evaluator reads their inline data directly).
 */
const SYNTHETIC_ADAPTER_TYPE = 'synthetic';
export function makeEphemeralPosition(input: {
  adapterType?: string;
  recordType?: string | null;
  data: unknown;
  originRef: EphemeralOriginRef;
  evidence?: Record<string, FieldEvidence>;
  resources?: Resource[];
}): EphemeralNode {
  return {
    adapterType: input.adapterType ?? SYNTHETIC_ADAPTER_TYPE,
    recordType: input.recordType ?? null,
    identity: { kind: 'unstable', data: input.data },
    originRef: input.originRef,
    ...(input.evidence ? { evidence: input.evidence } : {}),
    ...(input.resources && input.resources.length > 0
      ? { resources: input.resources }
      : {}),
  };
}

// ── Position readers ───────────────────────────────────────────────────────

/**
 * The node's data payload. Both a stable position's materialised cache and
 * an unstable position's inline content live here, so adapters that used to
 * read `position.data` across the `external-record`/`webhook-event` dual
 * guard now read uniformly. Undefined for a stable position the adapter
 * must materialise (and for the `meta` root).
 */
export function positionData(p: Position): unknown {
  return p.identity.data;
}

/**
 * The label a position's minted data names it by — the value an author types
 * to pick this member (Airtable's `{ Name }`, Sheets' `{ Title }`). ONE
 * convention for every member-labelling surface: the `positionArgs` value
 * enums and the walk's polymorphic-edge members both read through here, so an
 * adapter labels a member once and cannot disagree with itself. Prefers a
 * Title/Name field, else the first string value.
 */
export function positionLabel(p: Position): string | undefined {
  return positionLabelEntry(p)?.value;
}

/**
 * The label WITH the key it came from — for the caller that must state the
 * narrowing rather than just show the name (`Base WHERE \`Name\` == "CRM"`).
 *
 * It lives beside `positionLabel` because the two must never disagree about
 * which field named a member: a walk that displays `CRM` and an address that
 * narrows on a different key would send an author to a member they did not
 * pick. One convention, one place.
 */
export function positionLabelEntry(p: Position): { key: string; value: string } | undefined {
  const data = positionData(p);
  if (!data || typeof data !== 'object' || Array.isArray(data)) return undefined;
  const rec = data as Record<string, unknown>;
  for (const key of ['Title', 'Name', 'name', 'title']) {
    const v = rec[key];
    if (typeof v === 'string' && v) return { key, value: v };
  }
  for (const [key, v] of Object.entries(rec)) {
    if (typeof v === 'string' && v) return { key, value: v };
  }
  return undefined;
}

/** A stable position's durable external identity, else undefined. */
export function positionRecordId(p: Position): string | undefined {
  return p.identity.kind === 'stable' ? p.identity.recordId : undefined;
}

/** True for a stable external record (has a durable `recordId`). */
export function isStablePosition(p: Position): boolean {
  return p.identity.kind === 'stable';
}

// ── TransformSignature ─────────────────────────────────────────────────────
// Declared by each transform plugin (F4 registry stores them, R7 ports
// the existing plugins, R1 evaluator dispatches `#transform` through them).
//
// A transform augments the source graph with the nodes / edges /
// properties it declares in `additions`. After the transform runs, those
// new structures are accessible via regular traversal — see
// `../../expression_syntax.md` "Transforms add ephemeral nodes to the
// source graph".
//
// `dataDependency` separates two timings:
//   - `'none'`: the transform can run before extraction (it depends only
//     on the source node it was attached to).
//   - `'extracted_context'`: the transform needs the extracted context
//     from an ancestral `#extract` and must run after that extraction.
// The engine uses this to schedule transforms in the right phase.

const transformDataDependencySchema = z.enum(['none', 'extracted_context']);

/** Declared shape of a transform's parameter (the values the author writes
 *  in the `config:` object of `-[urls:#transform { plugin, config: {…} }]->`).
 *  Optional `required` covers the common case; everything else lives in the
 *  transform's free-form `description`. */
const transformParamSchema = z.object({
  name: z.string().min(1),
  type: expressionTypeSchema,
  required: z.boolean().optional(),
  description: z.string().optional(),
  /**
   * Engine-injected, NOT author-supplied: the engine fills this parameter
   * automatically from the extract source content (the `from [...]` the
   * transform runs over). It is excluded from the plugin's author-facing
   * argument list — the validator rejects passing it, autocomplete/hints don't
   * offer it, and the docs don't list it. `vc_url_retrieval`'s `content` is the
   * canonical case: `through [vc_url_retrieval]`, no argument.
   */
  auto: z.boolean().optional(),
});

export type TransformParam = z.infer<typeof transformParamSchema>;

/** What the transform contributes to the source graph at runtime. Each
 *  collection is a *declaration* (the schema of what gets added); the
 *  actual values are produced by the transform's `run` method (F4). */
const transformAdditionsSchema = z.object({
  /** Properties added directly to the source node the transform was
   *  attached to. Keyed by property name → value type. */
  properties: z.record(z.string(), expressionTypeSchema).optional(),
  /** Outgoing edges added to the source node, keyed by edge name. Edge
   *  destinations are described as ExpressionTypes (typically `record`
   *  or `list<record>`) — same vocabulary as `GenericShape.edges`. */
  edges: z.record(z.string(), genericEdgeSchema).optional(),
  /** Free-standing ephemeral nodes emitted by the transform that are not
   *  attached to the source node via an edge. Rare; most transforms
   *  publish their output as new edges instead. Each entry is the
   *  declared shape of the emitted node. */
  nodes: z.array(expressionTypeSchema).optional(),
});

export type TransformAdditions = z.infer<typeof transformAdditionsSchema>;

/** One thing a plugin's output carries: its value type, and whether the plugin
 *  may leave it unfilled. `ExpressionType` — the vocabulary `additions` and
 *  `params` already speak — says the type; `optional` is the one thing it
 *  cannot say, and it maps onto the checker's `T | absent` exactly. */
const transformOutputFieldSchema = z.object({
  type: expressionTypeSchema,
  /** The plugin may not fill this — a fetch that failed, a search that found
   *  nothing. Read downstream as `T | absent`, so it has to be discharged
   *  before it can be written anywhere that demands a value. */
  optional: z.boolean().optional(),
  description: z.string().optional(),
});

/**
 * What a PLAIN call to this plugin hands back (`page = fetch_url(url: …)`) —
 * on whichever plane it lives, which is the same two planes every bound value
 * in the language has:
 *
 *   - `value`   — one value, read as itself;
 *   - `record`  — several values read by name (`more.summary`);
 *   - `records` — a list of those, one per thing the plugin found
 *                 (`FIRST(pages).text`). The fields are the same for every
 *                 member, which is what lets one declaration type them all.
 *
 * A `through [ … ]` stage declares `additions` instead, and the two answer
 * different questions: `additions` is what reaches the EXTRACTOR, this is what
 * reaches a NAME. Absent means nobody has said, and the language keeps such a
 * plugin to stages.
 */
const transformOutputKindSchema = z.discriminatedUnion('kind', [
  z.object({
    kind: z.literal('value'),
    type: expressionTypeSchema,
    optional: z.boolean().optional(),
    description: z.string().optional(),
  }),
  z.object({
    kind: z.literal('record'),
    fields: z.record(z.string(), transformOutputFieldSchema),
    /** `{ … } | null`: the plugin may answer no record at all (a lookup that
     *  found nobody). Read downstream as `record | absent`, so a field is
     *  read off it with `?.`. */
    optional: z.boolean().optional(),
  }),
  z.object({
    kind: z.literal('records'),
    fields: z.record(z.string(), transformOutputFieldSchema),
    description: z.string().optional(),
  }),
]);

export type TransformOutputKind = z.infer<typeof transformOutputKindSchema>;

const transformSignatureSchema = z.object({
  /** Unique transform identifier — the value an author writes in
   *  `-[…:#transform { plugin: "<name>" }]->`. Must be unique across
   *  the framework-global registry. */
  name: z.string().min(1),
  /** Optional human-readable description, surfaced by the editor. */
  description: z.string().optional(),
  /** Declared parameters the author can pass via the `config:` object. */
  params: z.array(transformParamSchema),
  /** Timing dependency — see `TransformDataDependency` above. */
  dataDependency: transformDataDependencySchema,
  /**
   * What running this plugin may do — the DECLARED effect row (the checker
   * infers the same five facts for a movement by walking its body, and cannot
   * walk this one). It sits here, beside `params`, because this is the
   * plugin's surface: the same object an author's arguments are checked
   * against, kept in lockstep with the implementation by the same test.
   *
   * Declare it TRUTHFULLY: `reads` names the sources the plugin fetches from
   * in the words an author would use ("the web"), `ai` says it calls a model.
   * Absent is not "does nothing" — it is nobody having said, and the language
   * keeps such a plugin to `through [ … ]` stages, where the extraction
   * pipeline bounds what it can reach.
   *
   */
  effects: declaredEffectRowSchema.optional(),
  /** What the transform adds to the source graph (properties, edges,
   *  free-standing nodes). The editor uses this to power `data:` /
   *  field-mapping autocomplete after a `#transform` step in the
   *  traversal. */
  additions: transformAdditionsSchema,
  /**
   * What a PLAIN call hands back — see `transformOutputKindSchema`. Absent is
   * nobody having said, and the language keeps such a plugin to `through [ … ]`
   * stages, where its output goes to the extractor rather than to a name.
   *
   * Declare it TRUTHFULLY, field by field: a plugin that fills `summary` only
   * when it found something declares that field `optional`, and every read of
   * it downstream then has to discharge the absence.
   */
  output: transformOutputKindSchema.optional(),
});

export type TransformSignature = z.infer<typeof transformSignatureSchema>;

/**
 * Sentinel type id used in `describe(typeId)` to request the adapter's
 * meta-root descriptor — references on the returned descriptor are the
 * collections (entry points) reachable from the meta-position.
 */
export const ADAPTER_META_TYPE_ID = '__adapter_meta__';

// Re-export Expression for downstream modules (engine, evaluator) that operate
// against translation graphs.
export type { Expression };
