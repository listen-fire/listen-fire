// Base class for TG adapters — provides sensible defaults so new adapters
// only have to override the methods that actually differ from the common
// case. Three rough categories of defaults:
//
//   • Identity resolution → linked-object bridge match on `record.id`.
//     This is what most external adapters want; the engine pre-filters
//     candidates by adapterType + recordType, so all that's left is
//     matching the inbound record's id against `candidate.external_id`.
//
//   • Field-level reads → scalar lookup on the position's data payload
//     (`positionData(position)[fieldId]`). New adapters that cache their
//     record payload on the position get scalar reads for free; override
//     for adapters with computed/aliased fields or nested-envelope
//     payloads.
//
//   • Writes (create/update/delete) → throw a uniform
//     "not implemented" error. Source-only adapters inherit this and
//     get a clean diagnostic if anything ever tries to route writes
//     through them; target-capable adapters override.
//
// ── THE ONE RULE every adapter follows (name ↔ structured-identifier) ──
// A position's `recordType` is the TYPE ID: the `typeId` your own
// `listEntryPoints()` and `describe()` give the type. It is the one identity of
// a type, and it is what travels: in the catalog, in each call's `recordType`
// and in the stamp on every position you emit. The `displayName` is only what
// is shown; two types may share one, and a name that two entries hold resolves
// to neither (`resolveTypeRef` refuses it by naming both).
// Whatever else your API needs to route a call (a `{ baseId, tableId }`, a kind
// enum, a node-type UUID) stays PRIVATE: keep it in a per-adapter
// `typeId → routing` cache built from your own introspection, and resolve it on
// the first line of each method. Never encode it into a magic string. (See
// `airtable/` for the introspected-id reference and `native_valuations.ts` for
// the fixed-set variant.)
//
// The KG adapter is intentionally NOT built on this base — its source
// positions are `kg-node`/`kg-edge` rather than `external-record`, and
// its identity model is constraint-driven, not bridge-driven. Anything
// derived from `BaseAdapter` is, by convention, an external-system
// adapter.

import { eventAddressEventName } from 'movement-lang';

import type { Adapter } from 'module-runtime/adapter';
import type {
  RuntimeCapabilities,
  DeleteInput,
  DeleteResult,
  GetFieldValueInput,
  GetRelatedInput,
  RelatedResult,
  ResolveEntityInput,
  ResolveEntityResult,
  UpdateInput,
  UpdateResult,
  WriteInput,
  WriteResult,
} from 'engine-contracts';
import type { SchemaEntryPoint, SchemaTypeDescriptor } from 'engine-contracts';
import type { TriggerType } from 'engine-contracts';

import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import { positionData } from 'engine-contracts';
import {
  AdapterNameDriftError,
  memoizedResolver,
  naturalName,
  type ScopedResolver,
} from './name_resolution';

export abstract class BaseAdapter implements Adapter {
  abstract readonly adapterType: string;
  abstract readonly supportedTriggers: readonly TriggerType[];

  /**
   * External adapters get the plain whole-adapter capability set by default:
   * outgoing-only traversal, no edge properties, no resources. The KG (which
   * does NOT extend this base) overrides to enable all three; any external
   * adapter that genuinely supports one overrides this method.
   */
  runtimeCapabilities(): RuntimeCapabilities {
    return BASE_RUNTIME_CAPABILITIES;
  }

  abstract listEntryPoints(): Promise<SchemaEntryPoint[]>;
  abstract describe(typeId: string): Promise<SchemaTypeDescriptor | null>;

  /**
   * Name ⇄ internal-id resolver for THIS instance, memoized from the
   * instance's OWN `listEntryPoints()` / `describe()` (instances are
   * per-credential). A call names its type by `typeId`; field and edge names
   * resolve against that type through this, on each method's first line.
   *
   * `describe()` itself takes a `typeId` (its result FEEDS the resolver, so it
   * cannot depend on it): a caller holding a display name goes through
   * `resolveTypeRef` before calling `describe`.
   */
  protected readonly resolver: ScopedResolver = memoizedResolver(this);

  /**
   * Resolve a `describe(ref)` argument to this adapter's typeId. The typeId is
   * the one identity of a type; the display name is only what is shown. A
   * `ref` that is an entry's typeId resolves to itself. A `ref` that is the
   * display name of exactly one entry resolves to that entry's typeId, for a
   * caller (or a module's older stamp) that still names a type by its name. A
   * name two entries hold resolves to neither: it throws, naming both. Any
   * other `ref` is returned as it is (the adapter's own `describe` returns
   * null for an unknown one). Entries-only, memoized — never calls
   * `describe`, so there's no recursion.
   */
  protected async resolveTypeRef(ref: string): Promise<string> {
    if (this.entryIdentities === undefined) {
      this.entryIdentities = (async () => {
        const typeIds = new Set<string>();
        const typeIdsByDisplayName = new Map<string, string[]>();
        for (const entry of await this.listEntryPoints()) {
          typeIds.add(entry.typeId);
          const held = typeIdsByDisplayName.get(entry.displayName) ?? [];
          if (!held.includes(entry.typeId)) held.push(entry.typeId);
          typeIdsByDisplayName.set(entry.displayName, held);
        }
        return { typeIds, typeIdsByDisplayName };
      })();
      this.entryIdentities.catch(() => {
        this.entryIdentities = undefined;
      });
    }
    const { typeIds, typeIdsByDisplayName } = await this.entryIdentities;
    // An id is the identity, so a string that is one wins over a name another
    // entry happens to spell the same.
    if (typeIds.has(ref)) return ref;
    const held = typeIdsByDisplayName.get(ref);
    if (held === undefined) return ref;
    const [only, ...others] = held;
    if (only !== undefined && others.length === 0) return only;
    // Choosing one of several would route a read or a write to another
    // table, base or kind than the caller meant.
    throw new Error(
      `${this.adapterType}: the name '${ref}' is held by ${held.length} types (${held.map((id) => `'${id}'`).join(', ')}); name one by its type id.`,
    );
  }
  private entryIdentities?: Promise<{
    typeIds: ReadonlySet<string>;
    typeIdsByDisplayName: ReadonlyMap<string, readonly string[]>;
  }>;

  /**
   * Default identity resolution: match an inbound record against the
   * pre-filtered linked-object candidates by `record.id`. Covers the
   * "engine already bridged this record before" case. Override when the
   * adapter has native uniqueness rules to search against the live
   * external system (Attio's `is_unique` attribute filter, KG's
   * constraint-driven match).
   */
  async resolveEntity(input: ResolveEntityInput): Promise<ResolveEntityResult> {
    const recordId = (input.record as { id?: unknown } | null | undefined)?.id;
    if (typeof recordId !== 'string') return { candidates: [] };
    const candidate = input.candidates.find((c) => c.external_id === recordId);
    if (!candidate) return { candidates: [] };
    return {
      candidates: [{ adapterType: this.adapterType, externalId: recordId, data: {} }],
    };
  }

  /**
   * Default field read: scalar lookup on the position's data payload, keyed by
   * the adapter's OWN internal field id. The interface hands `fieldId` as the
   * program's NATURAL name (the field `displayName`) and the position carries
   * its type's `recordType` (a type id; the source-read wrapper stamps it, and
   * a module not yet restamped still stamps the display name); we translate the natural field to the internal id this instance's
   * data is keyed by, against that type, through THIS instance's own resolver.
   * Works for any position that carries its record inline. Adapters whose
   * records carry nested envelopes (Attio's `values` arrays, …) or
   * computed/aliased fields must override. Returns null when the position has
   * no data (a stable position the adapter must materialise, or meta).
   */
  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    if (input.position.adapterType !== this.adapterType) {
      throw new Error(
        `${this.adapterType}.getFieldValue received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    const data = positionData(input.position) as Record<string, unknown> | null | undefined;
    if (!data) return null;
    const fieldId = await this.resolveFieldId(input.position, input.fieldId);
    return data[fieldId] ?? null;
  }

  /**
   * Translate a NATURAL field name to this adapter's internal field id against
   * a position's type — the per-method first-line translation the interface
   * requires. The position's `recordType` is a type id (the source-read
   * wrapper stamps it; a module not yet restamped still stamps the display
   * name), so the field resolves directly through this instance's own resolver; a miss throws drift (Decision #4). When the
   * position has no type to resolve against (a typeless inbound node) there is
   * nothing to translate — the natural name is used as-is.
   */
  protected async resolveFieldId(
    position: GetFieldValueInput['position'],
    fieldNaturalName: string,
  ): Promise<string> {
    const typeName = position.recordType;
    if (typeName === null) return fieldNaturalName;
    const resolver = await this.resolver({ types: [typeName] });
    return resolver.fieldId(naturalName(typeName), naturalName(fieldNaturalName));
  }

  /**
   * Translate a NATURAL edge name to this adapter's READ-side reference id
   * (`getRelated` currency) against a position's NATURAL type — the per-method
   * first-line translation for traversal reads. A miss throws drift
   * (Decision #4).
   *
   * A TYPELESS position is an ERROR, not a case to handle (ruling
   * 2026-07-19). This used to fall back to scanning every described type for an
   * edge with a matching name — a whole-graph read on the write path, with no
   * collision policy, so on a graph where two types share an edge name it
   * silently picked one. It was the HOST guessing on the adapter's behalf.
   *
   * The producers were fixed instead: Slack names its file positions, the KG
   * joins the other end's node type, and the engine refuses an event it cannot
   * type. An adapter that mints a position knows what it is; nothing else can.
   */
  protected async resolveEdgeReadId(
    typeName: string | null,
    edgeNaturalName: string,
  ): Promise<string> {
    // The parameter stays nullable only because `SourcePosition.recordType`
    // still is; nothing may pass null and get an answer. Making the POSITION
    // type non-nullable is the structural finish (the producers are all fixed,
    // so it is unreachable in practice) — a ~47-site compiler-driven sweep,
    // deliberately not done in a tree another session is editing.
    if (typeName === null) {
      throw new AdapterNameDriftError(
        `${this.adapterType}: a position reached '${edgeNaturalName}' without a type. ` +
          `Nothing can resolve an edge without knowing what holds it — the position's minter must name its type.`,
      );
    }
    // An EVENT position's recordType is the engine's address KEY, not a type
    // name — so scoping by it looks up a type nobody described and the edge
    // name falls through unresolved. Ask the module that mints the key which
    // event it names; an ordinary type name comes back unchanged.
    //
    // Adapters whose events pin nothing were unaffected only because an
    // unpinned key IS the event name. Airtable pins base and table on every
    // event, so its `Record` edge never resolved to `record` and the row that
    // fired the listener was unreachable.
    const scope = eventAddressEventName(typeName);
    const resolver = await this.resolver({ types: [scope] });
    return resolver.edgeReadId(naturalName(scope), naturalName(edgeNaturalName));
  }

  /**
   * Default traversal: throws. Adapters that publish references in their
   * schema descriptor must implement this to back them — there's no
   * universal scalar fallback that does the right thing across systems.
   */
  async getRelated(_input: GetRelatedInput): Promise<RelatedResult[]> {
    throw this.notImplemented('getRelated');
  }

  /**
   * Default writes throw. Adapters that act as a target override the
   * three methods below; source-only adapters inherit the throws and
   * get a clear diagnostic if writes ever get routed to them.
   */
  async createRecord(_input: WriteInput): Promise<WriteResult> {
    throw this.notWriteCapable('createRecord');
  }
  async updateRecord(_input: UpdateInput): Promise<UpdateResult> {
    throw this.notWriteCapable('updateRecord');
  }
  async deleteRecord(_input: DeleteInput): Promise<DeleteResult> {
    throw this.notWriteCapable('deleteRecord');
  }

  protected notImplemented(method: string): Error {
    return new Error(`${this.adapterType}.${method} is not implemented`);
  }

  protected notWriteCapable(method: string): Error {
    return new Error(
      `${this.adapterType} is not configured as a write target — ${method} called`,
    );
  }
}
