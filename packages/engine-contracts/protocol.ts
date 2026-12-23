// Wire protocol schema — the single source of truth for the remote-adapter
// contract. Importable by the client (`RemoteAdapter`), the server kit and any
// third-party server, with no import from the engine or the run host.
//
// The protocol re-declares the adapter's input/result types as PLAIN zod,
// free of any database brand. They are structurally identical at runtime to
// the in-process `Adapter` interface's types (lf-platform's apps/api
// `translation_graph/adapter.ts`, `translation_graph/types.ts`); the point is
// that a third-party author depends on this package, never on the run host's
// generated database code. The schemas are strict on the envelope / error /
// page / cursor / method routing and lenient (`z.unknown()` / `.passthrough()`)
// on opaque or deeply-nested payload leaves (cursors, filters, native query
// bodies, Expressions, deep MutationContext internals, position `data`).
//
// Names on this wire are NATURAL names — a type's, field's or edge's display
// name — exactly what the in-process `Adapter` interface trades in. An
// adapter's own internal ids never cross it (record ids aside: those are
// identity, not names); each side resolves names to whatever it needs.

import { z } from 'zod';

import { RETIRED_MANIFEST_KEYS, retiredEntryKey } from './catalog';

// ── Envelope ───────────────────────────────────────────────────────────────

export const PROTOCOL_VERSION = '2';

/**
 * The header naming a team, both ways: the host sends it on every call to a
 * remote adapter, so a vendor serving several teams learns which install is
 * calling, and a vendor names its team in it at the push doors when one
 * credential is shared by several teams' installs.
 */
export const ADAPTER_TEAM_HEADER = 'x-listen-fire-team';

/** The same version as the manifest's `protocolVersion` field. A number there
 *  because manifests are hand-written files, where `2` is what an author types. */
export const MANIFEST_PROTOCOL_VERSION = 2;

/** The highest minor of version 2 this release speaks: a host reads 2.0 to
 *  2.`PROTOCOL_MINOR` (docs/contracts/adapter-protocol.md "Minors of version 2"). */
export const PROTOCOL_MINOR = 15;

/** The method that names a minor's feature, by name or by its ending
 *  (`<slot>.watch`). Data, so the Rust twin (module-wire
 *  `envelope::PROTOCOL_MINORS`) is test-held equal to it. */
export type ProtocolMinorUse = { method: string } | { methodEndingWith: string };

/** Each minor of version 2 whose hosts speak a method, and that method. A host
 *  speaking the minor may call it; a module offering it needs nothing of an
 *  older host, which never calls it, so offering one never raises the minor
 *  a module states. 2.10's is a method a module calls at its host
 *  (`plugins.invalidate`): an older host keeps no answers, so it has none to
 *  forget. A minor that names no method has no row: 2.0, 2.3
 *  (labelled poll events), 2.7 (`pollAgainAt`), 2.8 (`hostRelease` on a
 *  slot request), 2.9 (`proven` on an actor identity, gone from 2.10) and
 *  2.11 (two kinds of failed write), 2.12 (`requests`, `more`, `ceiling`), 2.13 (`exact` on a candidate) and 2.15 (`warnings` on a write's answer), each a host behaviour, and
 *  2.14 (a `jwtBearer` credential), a manifest declaration an older host refuses as it reads the manifest. */
export const PROTOCOL_MINORS: readonly { minor: number; feature: string; uses: ProtocolMinorUse }[] = [
  { minor: 1, feature: 'a <slot>.watch method', uses: { methodEndingWith: '.watch' } },
  { minor: 2, feature: 'work.enqueueIfAbsent', uses: { method: 'work.enqueueIfAbsent' } },
  { minor: 4, feature: 'refreshEventSubscription', uses: { method: 'refreshEventSubscription' } },
  { minor: 5, feature: 'awaitKeys', uses: { method: 'awaitKeys' } },
  { minor: 5, feature: 'waits.log', uses: { method: 'waits.log' } },
  { minor: 10, feature: 'plugins.invalidate', uses: { method: 'plugins.invalidate' } },
];

/** The minor a manifest states: what it needs its host to speak. That is 0
 *  unless its author declares a host behaviour the module relies on
 *  (`protocolMinor`). The methods it lists never raise it: a host calls only
 *  the methods it speaks, so an older host leaves a newer one alone. */
export function protocolMinorOf(manifest: { methods?: readonly string[]; protocolMinor?: number }): number {
  return manifest.protocolMinor ?? 0;
}

/** The minor whose hosts first speak `method`, for a host's refusal of a
 *  module that lacks a method the host needs (`movements.watch`, 2.1). */
export function minorIntroducing(method: string): number | undefined {
  return PROTOCOL_MINORS.find(({ uses }) => ('method' in uses ? uses.method === method : method.endsWith(uses.methodEndingWith)))?.minor;
}

function olderProtocolText(got: unknown, module: 'adapter' | 'module'): string {
  return (
    `protocolVersion: expected ${MANIFEST_PROTOCOL_VERSION}, got ${JSON.stringify(got) ?? 'nothing'} — ` +
    `this ${module} targets an older adapter protocol; update it to protocol version ${MANIFEST_PROTOCOL_VERSION}.`
  );
}

/** A manifest's `protocolVersion`, shared by the server's `manifest` answer and
 *  the installable manifest file so both refuse a module in the same words,
 *  naming which way it is out of step. */
export const WireManifestProtocolVersion = z.literal(MANIFEST_PROTOCOL_VERSION, {
  error: (issue) =>
    typeof issue.input === 'number' && issue.input > MANIFEST_PROTOCOL_VERSION
      ? `protocolVersion: expected ${MANIFEST_PROTOCOL_VERSION}, got ${issue.input} — this adapter targets a newer adapter protocol; upgrade to a release that speaks it.`
      : olderProtocolText(issue.input, 'adapter'),
});

/** A manifest's `protocolMinor`: absent is unstated, read as 2.0. */
export const WireManifestProtocolMinor = z.number().int().min(0).optional();

/** Who a refusal names: the module (absent when the caller names it itself),
 *  its slot for a core module, its package when the host found it, and the
 *  host refusing it with its own version. */
export interface ProtocolSpeaker {
  name?: string;
  slot?: string;
  package?: { name: string; version: string };
  host: { name: string; version: string };
}

/** Whether a host speaking 2.0 to 2.`PROTOCOL_MINOR` reads a module whose
 *  manifest is `raw`, and if not, why in words naming both sides. listen-fire's twin
 *  is `protocol::protocol_standing` (crates/lf), in the same words. */
export function protocolStanding(raw: unknown, speaker: ProtocolSpeaker): { ok: true } | { ok: false; message: string } {
  const field = (key: string) => (raw !== null && typeof raw === 'object' ? Reflect.get(raw, key) : undefined);
  const version = field('protocolVersion');
  const minor = field('protocolMinor');
  const named = speaker.name === undefined ? undefined : speaker.slot === undefined ? `external "${speaker.name}"` : `core module "${speaker.name}" (${speaker.slot} slot)`;
  const subject = named === undefined ? undefined : speaker.package === undefined ? named : `${named} (${speaker.package.name} ${speaker.package.version})`;
  const prefixed = (text: string) => (subject === undefined ? text : `${subject}: ${text}`);
  const host = `this ${speaker.host.name} (${speaker.host.version}) speaks ${MANIFEST_PROTOCOL_VERSION}.0–${MANIFEST_PROTOCOL_VERSION}.${PROTOCOL_MINOR}`;
  if (typeof version === 'number' && version > MANIFEST_PROTOCOL_VERSION) {
    return { ok: false, message: prefixed(`${subject === undefined ? 'it ' : ''}speaks adapter protocol ${version}; ${host}. Upgrade ${speaker.host.name}.`) };
  }
  if (version !== MANIFEST_PROTOCOL_VERSION) {
    return { ok: false, message: prefixed(olderProtocolText(version, speaker.slot === undefined ? 'adapter' : 'module')) };
  }
  if (minor === undefined) return { ok: true };
  if (typeof minor !== 'number' || !Number.isInteger(minor) || minor < 0) {
    return { ok: false, message: prefixed(`protocolMinor: expected a whole number, got ${JSON.stringify(minor)}.`) };
  }
  if (minor <= PROTOCOL_MINOR) return { ok: true };
  const stated = `${MANIFEST_PROTOCOL_VERSION}.${minor}`;
  const older = speaker.package === undefined ? 'a version of it' : `a ${speaker.package.name}`;
  return {
    ok: false,
    message:
      `${subject ?? 'it'} speaks adapter protocol ${stated}; ${host}. ` +
      `Upgrade ${speaker.host.name} to a release that speaks ${stated} (the protocol's Changes list names it), ` +
      `or use ${older} that speaks ${MANIFEST_PROTOCOL_VERSION}.${PROTOCOL_MINOR} or lower.`,
  };
}

/** A credential's fields as stored, every value a string (`expires_at` an ISO
 *  time). */
export const WireCredentialFields = z.record(z.string(), z.string());

/** The resolved credential a request carries to a module that declares one
 *  (`credentials` on the manifest, each declaration an ALTERNATIVE way to
 *  connect): the credential the CONNECTION names
 *  (`connect hs_alice using alice_hubspot`), under the declared name it fills.
 *  The install's own server secret is the request's auth header, never this. */
export const WireCredential = z.object({
  name: z.string().min(1),
  fields: WireCredentialFields,
});
export type WireCredentialShape = z.infer<typeof WireCredential>;

/** Fields a module changed (a refreshed token, a rotated refresh token),
 *  merged over the stored ones and written back by the host. Only the named
 *  fields change. */
export const WireCredentialUpdate = z.object({
  name: z.string().min(1),
  fields: WireCredentialFields,
});
export type WireCredentialUpdateShape = z.infer<typeof WireCredentialUpdate>;

/** What a call spent on a paid service, in the engine's cost-line terms: the
 *  host adds it to the run's spend, so the run's cost cap (`maxRunCostUsd`)
 *  counts it. `label` names the service in the trace and usage records. */
export const WireCostLine = z.object({
  microdollars: z.number().int().nonnegative(),
  label: z.string().min(1),
});
export type WireCostLineShape = z.infer<typeof WireCostLine>;

/** A module's construction arguments (an Airtable base, a spreadsheet), by
 *  the names its manifest's `settings` declare, as the install holds them. */
export const WireModuleSettingValues = z.record(z.string(), z.string());

/** The limits door a call hands a module that declares `hostLimits`: where
 *  to ask before each request to its provider, and the ticket (the bearer)
 *  that names this call to the host. Good until the call answers. */
export const WireHostLimitsDoor = z.object({
  url: z.string().min(1),
  ticket: z.string().min(1),
});
export type WireHostLimitsDoorShape = z.infer<typeof WireHostLimitsDoor>;

/** What a run may still spend, as the host contract spells it: null, no cap. */
export const WireBudget = z.object({ remainingMicrodollars: z.number().nullable() });
export type WireBudgetShape = z.infer<typeof WireBudget>;

export const RpcRequest = z.object({
  protocolVersion: z.string(),
  method: z.string(),
  cacheScopeId: z.string(),
  params: z.unknown().optional(),
  /** Within version 2: absent for a server that declares no credential. The
   *  one credential the connection names (`using`), under the declared
   *  alternative it fills. Never more than one: a module that needs two
   *  secrets declares them as fields of one credential. A `credentials` list
   *  from an older host is ignored. */
  credential: WireCredential.optional(),
  /** Within version 2: the install's declared settings. */
  settings: WireModuleSettingValues.optional(),
  /** Within version 2: the limits door, on a call to a module that declares
   *  `hostLimits` from a host that offers one. Absent, the host counted the
   *  call itself and the module asks nobody. */
  hostLimits: WireHostLimitsDoor.optional(),
  /** Within version 2: where the install's inbound requests reach a module
   *  that takes any (its webhook door), when the host serves one. A module
   *  hands out a link to itself with it. */
  inbound: z.object({ url: z.string() }).optional(),
  /** Within version 2: on a call a step of a run makes, what that run may
   *  still spend (null: no cap). Absent on a call made outside a step. A
   *  module that asks the host's models passes it on with each ask. */
  budget: WireBudget.optional(),
});
export type RpcRequestShape = z.infer<typeof RpcRequest>;

export const RpcError = z.object({
  code: z.string(),
  message: z.string(),
  retryable: z.boolean(),
  /** A refused write's kind and fields (`{ kind, fields? }`), beside
   *  `write_not_applied`. A host copies what has the stated shape and hands it
   *  on (`writeRefusalOf`); whether a handler takes it is the engine's. */
  refusal: z.unknown().optional(),
});
export type RpcErrorShape = z.infer<typeof RpcError>;

/** The `code` of a failure that says the provider refused the request's
 *  credential (an expired or revoked token): the host refreshes that
 *  credential and retries the call once. */
export const CREDENTIAL_REFUSED_CODE = 'credential_refused';

/** The `code` of a write the vendor refused or never received: nothing changed
 *  there, and sending it again is safe. */
export const WRITE_NOT_APPLIED_CODE = 'write_not_applied';

/** The `code` of a write that may have reached the vendor (its answer was lost,
 *  or it failed in a way that does not say): sending it again may apply it
 *  twice. */
export const WRITE_MAY_HAVE_APPLIED_CODE = 'write_may_have_applied';

/** The `code` of a call whose model ask was refused past the run's budget. */
export const BUDGET_SPENT_CODE = 'budget_spent';

/** What a host says of priced work it refused because the run's budget is spent: listen-fire's words, on every host. */
export const BUDGET_SPENT_MESSAGE = "this run's cost budget is spent: the priced call was refused before it started";

/** A thrown value's message, read from any object that carries one. */
export function thrownMessage(err: unknown): string {
  const message: unknown = typeof err === 'object' && err !== null ? Reflect.get(err, 'message') : undefined;
  return typeof message === 'string' ? message : String(err);
}

/** A refused write as a host hands it to the engine (`detail.refusal`), and
 *  as the kit and the host both read it: the module's kind, its own sentence,
 *  and its fields (`{}` when it sent none). */
export interface WriteRefusal {
  kind: string;
  message: string;
  fields: Record<string, unknown>;
}

/**
 * The one TypeScript rule for a module's refusal: an object whose `kind` is
 * non empty text. `fields` that is not an object is `{}`. Anything else is no
 * refusal, and the failure is a plain write not applied. The Rust hosts hold
 * the same rule (crates/lf `remote.rs` `refusal_detail`, the embedding entry).
 */
export function writeRefusalOf(refusal: unknown, message: unknown): WriteRefusal | undefined {
  if (typeof refusal !== 'object' || refusal === null || typeof message !== 'string') return undefined;
  const kind: unknown = Reflect.get(refusal, 'kind');
  if (typeof kind !== 'string' || kind === '') return undefined;
  const fields: unknown = Reflect.get(refusal, 'fields');
  const asObject = typeof fields === 'object' && fields !== null && !Array.isArray(fields) ? Object.fromEntries(Object.entries(fields)) : {};
  return { kind, message, fields: asObject };
}

/** The name of the read only member each of the kit's write error classes
 *  carries, set by the class itself so a module's own subclass has it whatever
 *  it names itself. Its value is a `WriteOutcome`. */
export const WRITE_OUTCOME_MEMBER = 'writeOutcome';

/** Which outcome a failed write was: the vendor refused it for a reason a
 *  program may handle, it was not applied, or it may have been applied. */
export type WriteOutcome = 'refused' | 'not_applied' | 'may_have_applied';

function writeOutcomeOf(e: object): WriteOutcome | undefined {
  const member: unknown = Reflect.get(e, WRITE_OUTCOME_MEMBER);
  if (member === 'refused' || member === 'not_applied' || member === 'may_have_applied') return member;
  // A module that bundles an older copy of the kit throws classes with no such member.
  const name: unknown = Reflect.get(e, 'name');
  if (name === 'WriteRefusedError') return 'refused';
  if (name === 'WriteNotAppliedError') return 'not_applied';
  if (name === 'WriteMayHaveAppliedError') return 'may_have_applied';
  return undefined;
}

/**
 * The first write error on `err` or its `cause` chain (as deep as
 * `networkErrorCode` looks), as the answer a module gives and the host reads:
 * the code, and the refusal when the error is a `WriteRefusedError` that holds
 * one. A module that wraps the kit's error in its own keeps the distinction;
 * a refusal answers with its own message, not the wrapper's. The kit's classes
 * say which outcome they are by `WRITE_OUTCOME_MEMBER`, which a module's own
 * subclass inherits; the class name is the fallback.
 */
export function writeFailureUnder(err: unknown): { code: typeof WRITE_NOT_APPLIED_CODE | typeof WRITE_MAY_HAVE_APPLIED_CODE; refusal?: WriteRefusal } | undefined {
  for (let e: unknown = err, depth = 0; typeof e === 'object' && e !== null && depth < 4; e = Reflect.get(e, 'cause'), depth++) {
    const outcome = writeOutcomeOf(e);
    if (outcome === 'refused') {
      const refusal = writeRefusalOf(Reflect.get(e, 'refusal'), thrownMessage(e));
      if (refusal !== undefined) return { code: WRITE_NOT_APPLIED_CODE, refusal };
    }
    if (outcome === 'refused' || outcome === 'not_applied') return { code: WRITE_NOT_APPLIED_CODE };
    if (outcome === 'may_have_applied') return { code: WRITE_MAY_HAVE_APPLIED_CODE };
  }
  return undefined;
}

/** The provider's throttle signal, in seconds: it asked for no further call
 *  on this credential (or install) for that long. The host's limiter holds
 *  every call there until then. Whatever arrived is kept: the one reader of a
 *  named wait (module-runtime's `namedWait`) says what it is, so a value it
 *  cannot read costs the call a logged one second hold, not its whole answer. */
export const WireRetryAfter = z.unknown().optional();

/** How many web requests the call sent, a whole number of 0 or more. Anything
 *  else reads as absent (the host then counts the call as one request), as a
 *  cost line that cannot be read is dropped. */
export const WireRequestCount = z.number().int().nonnegative().optional().catch(undefined);

// `credentialUpdate` rides a failure too: a module that refreshed and was then
// refused must still hand back the rotated refresh token, or it is lost.
// `cost` rides a failure too: money spent is spent. `retryAfter` rides either:
// a provider may say "slow down" on a call it answered.
export const RpcResponse = z.discriminatedUnion('ok', [
  z.object({
    ok: z.literal(true),
    result: z.unknown().optional(),
    credentialUpdate: WireCredentialUpdate.optional(),
    cost: z.array(WireCostLine).optional(),
    requests: WireRequestCount,
    retryAfter: WireRetryAfter,
  }),
  z.object({
    ok: z.literal(false),
    error: RpcError,
    credentialUpdate: WireCredentialUpdate.optional(),
    cost: z.array(WireCostLine).optional(),
    requests: WireRequestCount,
    retryAfter: WireRetryAfter,
  }),
]);
export type RpcResponseShape = z.infer<typeof RpcResponse>;

// ── Wire DTOs ────────────────────────────────────────────────────────────────
// Structural mirrors of the adapter's TS types. Opaque/huge leaves use
// `z.unknown()`; we validate STRUCTURE, not every leaf.

/** Mirror of `PositionIdentity` — stable external record OR unstable inline. */
export const WirePositionIdentity = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('stable'), recordId: z.string(), data: z.unknown().optional() }),
  z.object({ kind: z.literal('unstable'), data: z.unknown().optional() }),
]);

/** Mirror of `EphemeralOriginRef` — provenance for synthetic positions. */
export const WireEphemeralOriginRef = z.union([
  z.object({
    kind: z.literal('extract'),
    extractStepId: z.string(),
    nodeId: z.string(),
  }),
  z.object({
    kind: z.literal('transform'),
    transformName: z.string(),
    emissionIndex: z.number(),
    nodeId: z.string(),
  }),
  // A position from a `#resources` traversal off an extract node.
  z.object({
    kind: z.literal('resource'),
    resourceId: z.string().optional(),
    nodeId: z.string(),
  }),
]);

/** Mirror of `SourcePosition` (`Position`), including the members an
 *  `EphemeralNode` adds. `data` stays opaque. The evidence and resource
 *  mirrors are declared further down, hence `lazy`. A position's resources
 *  are the engine's own, echoed back unchanged: their file refs are host
 *  descriptors, not the wire's spelling, so `fileRef` stays opaque here (as
 *  it does on evidence's `sourceResourceRef`). */
export const WireSourcePosition = z.object({
  adapterType: z.string(),
  recordType: z.string().nullable(),
  identity: WirePositionIdentity,
  originRef: WireEphemeralOriginRef.optional(),
  evidence: z.lazy(() => z.record(z.string(), WireFieldEvidence)).optional(),
  resources: z.lazy(() => z.array(WireResource.extend({ fileRef: z.unknown().optional() }))).optional(),
});
export type WireSourcePositionShape = z.infer<typeof WireSourcePosition>;

/**
 * A LANDED record position — one a remote server hands back as a read/traversal
 * RESULT (`getRelated`, `iterateRelated`, `edgesFrom`'s `targetPositions`), as
 * opposed to a position the engine sends as a request param (which may echo a
 * not-yet-narrowed position and stays covered by the plain `WireSourcePosition`
 * above). Mirrors THE ONE RULE the in-process framework already enforces
 * (`adapters/base.ts` — every landed position carries a concrete `recordType`,
 * `AdapterNameDriftError` otherwise) at the one boundary that rule didn't reach:
 * a third-party server answering with a null type used to flow straight into
 * the engine's narrowing, which assumes it cannot happen. Rejected at parse
 * instead, the same failure class as the in-process drift error.
 */
export const WireLandedRecordPosition = WireSourcePosition.extend({
  recordType: z.string({
    error:
      'a landed record position must name its type — an adapter minted a position ' +
      'without one (THE ONE RULE, adapters/base.ts). A typeless position cannot resolve ' +
      'a field or an edge.',
  }),
});
export type WireLandedRecordPositionShape = z.infer<typeof WireLandedRecordPosition>;

/** Mirror of `Actor` (mutation_context). */
export const WireActor = z.object({
  type: z.enum(['user', 'api-token', 'system']),
  id: z.string().nullable(),
});

/** Mirror of the trigger-side `InboundRecordRef` (triggers/types). */
export const WireInboundRecordRef = z.object({
  adapterType: z.string(),
  externalId: z.string(),
  recordType: z.string().optional(),
});

/** Mirror of the target-role `ExternalRecordRef` currency (adapter.ts §3.1):
 *  the flat shape `resolveEntity` candidates and write results share. */
export const WireExternalRecordRef = z.object({
  adapterType: z.string(),
  externalId: z.string(),
  recordType: z.string().optional(),
  url: z.string().optional(),
  data: z.record(z.string(), z.unknown()),
});

/** A `resolveEntity` candidate: a record, and optionally the target's own
 *  verdict that its rule found exactly this record (adapter.ts `ResolveCandidate`). */
export const WireResolveCandidate = WireExternalRecordRef.extend({ exact: z.boolean().optional() });

/** A record that landed on a listen's edge, as a fired run's event carries it
 *  (the same shape as an arrival's `WireAwaitLanding`, below). */
const WireTriggerLanding = z.object({ recordId: z.string().optional(), recordType: z.string().optional(), fields: z.record(z.string(), z.unknown()) });

/** Mirror of `TriggerEvent` (triggers/types). `payload` is opaque. */
export const WireTriggerEvent = z.object({
  pipelineInputId: z.string(),
  adapterType: z.string(),
  objectType: z.string().optional(),
  triggerEntryId: z.string().optional(),
  triggerType: z.enum(['snapshot', 'poll', 'changes-feed', 'webhook', 'mutation', 'extraction', 'arrival']),
  payload: z.unknown().optional(),
  changeType: z.enum(['create', 'update', 'delete']).optional(),
  actor: WireActor.optional(),
  snapshotRunId: z.string().optional(),
  snapshotComplete: z.boolean().optional(),
  recordId: z.string().optional(),
  externalRecordRef: WireInboundRecordRef.optional(),
  changedFields: z.array(z.string()).optional(),
  occurredAt: z.string().optional(),
  /** The source's own id for the occurrence, carried from the event that
   *  made this one (`WireDiscriminableEvent.idempotencyKey`). */
  idempotencyKey: z.string().optional(),
  /** What fired a listen on a traversal (`triggerType: 'arrival'`, 2.6),
   *  what it is about (2.7). */
  arrival: z
    .object({
      adapterType: z.string(),
      edge: z.string(),
      landing: WireTriggerLanding,
      parents: z.array(WireTriggerLanding.nullable()).optional(),
      about: z.object({ recordType: z.string(), externalId: z.string() }).optional(),
    })
    .optional(),
});
export type WireTriggerEventShape = z.infer<typeof WireTriggerEvent>;

/**
 * Mirror of `LinkedObject` — only the fields `resolveEntity` reads off a
 * candidate. `data` is opaque JSONB; brands collapse to plain strings.
 */
export const WireLinkedObject = z
  .object({
    id: z.string(),
    team_id: z.string(),
    node_id: z.string(),
    external_id: z.string(),
    adapter_type: z.string(),
    external_object_type: z.string().nullable().optional(),
    data: z.unknown().optional(),
  })
  .passthrough();
export type WireLinkedObjectShape = z.infer<typeof WireLinkedObject>;

/**
 * The wire's spelling of a `FileRef`. `source` names the owner TYPE and the
 * owner's handle — never a credential, which stays on Listen-Fire's side: the
 * remote adapter translates between this and the descriptor that names the
 * owning install (`RemoteAdapter`), and sends the handle back to the server
 * in `resolveFileRef`.
 */
export const WireFileRef = z.object({
  // The descriptor's spelling, read by nobody: what makes a ref a file is the
  // field it sits in (one the catalog declares a file) or a resource's
  // `fileRef` slot. Optional, so a remote that omits it is not refused.
  __brand: z.literal('FileRef').optional(),
  name: z.string().optional(),
  contentType: z.string().optional(),
  size: z.number().optional(),
  source: z
    .object({ ownerAdapterType: z.string(), handle: z.string() })
    .optional(),
  /** A short-lived, fetchable Listen-Fire URL for the bytes. Set by the sending side
   *  when a FileRef is written INTO a remote adapter: the boundary buffers the
   *  bytes to S3 (`exposeFile`) and passes the URL here, since raw bytes can't
   *  ride the JSON envelope. The remote server GETs the bytes from it. */
  url: z.string().optional(),
});
export type WireFileRefShape = z.infer<typeof WireFileRef>;

/** Mirror of `Fact`. */
export const WireFact = z.object({
  s: z.string(),
  p: z.string(),
  o: z.string(),
  t: z.string().optional(),
});

/** Mirror of `ResourceProvenance` (`4d_resources.md`) — the flat
 *  `ExternalRecordRef` currency plus the source `field`. */
export const WireResourceProvenance = WireExternalRecordRef.extend({
  field: z.string().optional(),
});

/**
 * Mirror of `Resource`. `id` is a plain optional string (NOT a branded
 * ResourceId). Deep bags (`data`, `metadata`) stay opaque.
 */
export const WireResource = z.object({
  id: z.string().optional(),
  externalId: z.string().optional(),
  type: z.enum(['URL', 'EMAIL', 'WHATSAPP', 'FILE', 'TEXT']).optional(),
  name: z.string().optional(),
  url: z.string().nullable().optional(),
  // Bytes for FILE resources ride on `fileRef` (P3/P5); `url` is display-only.
  fileRef: WireFileRef.optional(),
  contentType: z.string().nullable().optional(),
  data: z.record(z.string(), z.unknown()).optional(),
  content: z.string().optional(),
  metadata: z.record(z.string(), z.unknown()).optional(),
  // Node-level resource provenance (`4d_resources.md`): facts extracted from
  // the resource + where it came from. Carried on `WriteInput.resources`.
  facts: z.array(WireFact).optional(),
  provenance: WireResourceProvenance.optional(),
});
export type WireResourceShape = z.infer<typeof WireResource>;

/** Mirror of `FieldEvidence` (per-field write provenance, 3b §3.3). */
export const WireFieldEvidence = z.object({
  quote: z.string().optional(),
  startOffset: z.number().optional(),
  endOffset: z.number().optional(),
  type: z.enum(['extraction', 'user_edit', 'retrieval']).optional(),
  sourceResourceRef: z
    .object({ externalId: z.string().optional(), fileRef: z.unknown().optional() })
    .optional(),
});

/**
 * Mirror of `MutationContext`. The deep internals (full source provenance)
 * stay opaque via passthrough — we validate the structural envelope only.
 */
export const WireMutationContext = z
  .object({
    source: z.record(z.string(), z.unknown()),
    occurredAt: z.string(),
    actorId: z.string().optional(),
  })
  .passthrough();
export type WireMutationContextShape = z.infer<typeof WireMutationContext>;

/** Mirror of the opaque target-role `UniquenessConstraints` (3b §3.2) —
 *  OR-of-AND of `{ field, fuzzy? }` over the adapter's own field names. */
export const WireUniquenessConstraints = z.object({
  any: z.array(
    z.object({
      all: z.array(z.object({ field: z.string(), fuzzy: z.boolean().optional() })),
    }),
  ),
});
export type WireUniquenessConstraintsShape = z.infer<typeof WireUniquenessConstraints>;

/** Mirror of `RelatedResult`. `position` is a landed record — a traversal
 *  result the adapter is handing back as something the engine can resolve
 *  fields/edges off — so it must name its type (`WireLandedRecordPosition`). */
export const WireRelatedResult = z.object({
  position: WireLandedRecordPosition,
  edgeId: z.string().optional(),
  // Values of the fields the request named, keyed by the strings it sent; a
  // key left out is asked for with getFieldValue.
  fields: z.record(z.string(), z.unknown()).optional(),
});
export type WireRelatedResultShape = z.infer<typeof WireRelatedResult>;

// ── Schema-introspection DTOs ────────────────────────────────────────────────
// Mirror `SchemaEntryPoint` / `SchemaTypeDescriptor` structurally. Field /
// reference descriptors stay loose (passthrough) — the editor consumes the
// rich shape, but the wire contract only needs the structural envelope.
// Passthrough is what carries the per-edge declarations a remote adapter makes
// (`capability`, `readable`, `fires`, `sequenced`) back across the wire intact;
// naming a field here would START stripping the ones we forgot to name.

export const WireSchemaFieldDescriptor = z.object({ fieldId: z.string() }).passthrough();
export const WireSchemaReferenceDescriptor = z.object({ fieldId: z.string() }).passthrough();

export const WireSchemaEntryPoint = z
  .object({
    typeId: z.string(),
    displayName: z.string(),
    writable: z.boolean(),
    readable: z.boolean(),
  })
  .passthrough();
export type WireSchemaEntryPointShape = z.infer<typeof WireSchemaEntryPoint>;

export const WireSchemaTypeDescriptor = z
  .object({
    typeId: z.string(),
    displayName: z.string(),
    fields: z.array(WireSchemaFieldDescriptor),
    references: z.array(WireSchemaReferenceDescriptor),
    /** The type's records can be removed by `deleteRecord` (absent ⇒ no) —
     *  named because it is the one promise `delete` is checked against
     *  ; it is optional, so an older server is unchanged. */
    deletable: z.boolean().optional(),
    /** The ways the system may refuse a write of the type (absent ⇒ none);
     *  optional, so an older server is unchanged. What a refusal may say is
     *  held by `schemaTypeDescriptorSchema`. */
    refusals: z
      .array(
        z
          .object({
            kind: z.string(),
            description: z.string().optional(),
            fields: z.record(z.string(), z.object({ kind: z.string(), cardinality: z.enum(['one', 'many']).optional() }).passthrough()).optional(),
          })
          .passthrough(),
      )
      .optional(),
  })
  .passthrough();
export type WireSchemaTypeDescriptorShape = z.infer<typeof WireSchemaTypeDescriptor>;

/**
 * Mirror of `EdgesFromResult` — one hop of the meta-graph walk. The node is
 * the same descriptor `describe` returns; `targetPositions` carries the path
 * on from each edge, keyed by its `fieldId`. `nextCursor` is opaque, like
 * every other cursor on this wire.
 */
export const WireEdgesFromResult = z
  .object({
    descriptor: WireSchemaTypeDescriptor,
    // Each entry is what the caller echoes back as `edgesFrom`'s next
    // position to follow that edge — a landed record, not a request echo.
    targetPositions: z.record(z.string(), WireLandedRecordPosition).optional(),
    nextCursor: z.unknown().optional(),
  })
  .passthrough();
export type WireEdgesFromResultShape = z.infer<typeof WireEdgesFromResult>;

// ── Entity-resolution DTOs ───────────────────────────────────────────────────

export const WireResolveEntityInput = z.object({
  record: z.record(z.string(), z.unknown()),
  recordType: z.string(),
  candidates: z.array(WireLinkedObject),
  constraints: WireUniquenessConstraints,
});

/**
 * `resolveEntity` result. Canonically `{ candidates: [...] }`, but a bare
 * array of candidates is coerced to that shape first: a list of matches is a
 * naturally array-shaped return, and earlier handbook wording told authors a
 * minimal implementation "may always return []". Tolerating the bare array
 * keeps such adapters working instead of failing the write path with a cryptic
 * "expected object, received array".
 */
export const WireResolveEntityResult = z.preprocess(
  (value) => (Array.isArray(value) ? { candidates: value } : value),
  z.object({
    candidates: z.array(WireResolveCandidate),
  }),
);

// ── Field / traversal DTOs ───────────────────────────────────────────────────

export const WireGetFieldValueInput = z.object({
  position: WireSourcePosition,
  fieldId: z.string(),
});

/**
 * Mirror of `GetRelatedInput`. NOTE: NO `fetchCache` — it was removed in
 * phase 1; cache is now instance-internal to the adapter. `nativeFilter`
 * stays opaque.
 */
export const WireGetRelatedInput = z.object({
  position: WireSourcePosition,
  fieldId: z.string(),
  direction: z.enum(['outgoing', 'incoming']),
  nativeFilter: z.unknown().optional(),
  // The hop's pushed WHERE / ORDER BY / LIMIT — hints the adapter may ignore
  // (the engine re-applies them). The WHERE Expression stays opaque.
  where: z.unknown().optional(),
  orderBy: z.object({ fieldId: z.string(), direction: z.enum(['asc', 'desc']) }).optional(),
  limit: z.number().optional(),
  // The fields the program reads off these records, each as getFieldValue
  // would be asked for it — a hint the adapter may answer in each item's
  // `fields` or ignore.
  fields: z.array(z.string()).optional(),
});

// ── Write DTOs ───────────────────────────────────────────────────────────────

export const WireWriteInput = z
  .object({
    recordType: z.string(),
    fields: z.record(z.string(), z.unknown()),
    evidence: z.record(z.string(), WireFieldEvidence).optional(),
    // Node-level resource provenance (`4d_resources.md`) — persisted by the
    // adapter as part of the same write, deduped on the stable `Resource.id`.
    resources: z.array(WireResource).optional(),
    mutationContext: WireMutationContext,
    // The write's parent set — a list of 0/1/N parents. A linked write is
    // just the 1-element case of the general N-parent (tuple-path) create.
    // See `WriteInput.parentLinks`.
    parentLinks: z
      .array(
        z.object({
          recordType: z.string(),
          externalId: z.string(),
          edgeName: z.string(),
          // The parent's payload in its own adapter's shape (`ParentLink.data`).
          data: z.record(z.string(), z.unknown()).optional(),
        }),
      )
      .optional(),
    bridgeToExternal: z
      .object({
        adapterType: z.string(),
        recordId: z.string(),
        recordType: z.string().optional(),
      })
      .optional(),
  })
  .passthrough();

export const WireUpdateInput = WireWriteInput.extend({ externalId: z.string() });

export const WireDeleteInput = z.object({
  recordType: z.string(),
  externalId: z.string(),
  mutationContext: WireMutationContext,
});

/** Plain texts a write's answer may carry; each is a warning on the run. The
 *  member goes through unjudged: the write has landed, and the engine is the
 *  one place that reads it (a `warnings` that is not a list of text is traced
 *  as one warning), so the wire never turns a side note into a failed write.
 *  Typed as what a module should send; a wrong answer is the module's. */
const WireWriteWarnings = z.custom<readonly string[]>(() => true).optional();

/** Write results are the flat `ExternalRecordRef` currency plus opaque
 *  mutation events. `UpdateResult` shares the shape. */
export const WireWriteResult = WireExternalRecordRef.extend({
  // RecordMutationEvents stay opaque (deep KG internals).
  events: z.array(z.unknown()).optional(),
  warnings: WireWriteWarnings,
}).passthrough();

/** NOT-FOUND contract (3b): an `updateRecord` is a write BY id; when the target
 *  is gone the adapter returns the typed `{ notFound: true }` signal instead of
 *  the written record. The wire result is therefore the union of the success
 *  arm and that signal, so a remote adapter's not-found faithfully round-trips
 *  back to the engine's bind self-heal rather than being rejected at parse. */
export const WireUpdateNotFound = z.object({ notFound: z.literal(true) });

/** What became of the parent association an update named. OPTIONAL on the wire:
 *  a connector written before this fact existed reports nothing, and the
 *  boundary reads that silence as "this server has no way to attach a matched
 *  record" rather than inventing a link it cannot vouch for. */
export const WireParentAssociation = z.enum(['made', 'already', 'unsupported', 'none']);

export const WireUpdateWriteResult = WireWriteResult.extend({
  association: WireParentAssociation.optional(),
});

export const WireUpdateResult = z.union([WireUpdateWriteResult, WireUpdateNotFound]);

export const WireDeleteResult = z
  .object({
    events: z.array(z.unknown()).optional(),
    warnings: WireWriteWarnings,
  })
  .passthrough();

/** Mirror of `LinkRecordsInput` / `UnlinkRecordsInput` — two existing records
 *  and the edge between them, named from the FROM side's type. */
const WireLinkRecordEndpoint = z.object({ recordType: z.string(), externalId: z.string() });

export const WireLinkRecordsInput = z.object({
  from: WireLinkRecordEndpoint,
  edgeName: z.string(),
  to: WireLinkRecordEndpoint,
  mutationContext: WireMutationContext,
});

export const WireReadInput = z.object({
  recordType: z.string(),
  externalId: z.string(),
  fieldIds: z.array(z.string()).optional(),
});

// ── Filter pushdown DTOs ─────────────────────────────────────────────────────

export const WireTranslateFilterInput = z.object({
  // Expression is opaque on the wire.
  expression: z.unknown().optional(),
  entityType: z.string(),
});

export const WireFilterTranslationResult = z.object({
  native: z.unknown().optional(),
  // Residual Expression stays opaque.
  residual: z.unknown().nullable().optional(),
});

// ── Resource / dedup / misc DTOs ─────────────────────────────────────────────

export const WireDedupRules = z.object({
  constraints: z.array(
    z.object({
      entries: z.array(
        z.object({
          propertyTypeId: z.string(),
          fuzzy: z.boolean(),
        }),
      ),
    }),
  ),
});

export const WireGetDedupRulesInput = z.object({ typeRef: z.string() });

export const WireDescribeOpaqueIdInput = z.object({
  fieldPath: z.string(),
  value: z.string(),
});



// Field functions (e.g. Slack's SLACK_MESSAGE) — see
// plans/2026-06-06-target-composer-functions. Fully serialisable: the engine
// passes the evaluated brief + bare data values; the (remote) adapter returns
// the composed value.
export const WireInvokeFieldFunctionInput = z.object({
  recordType: z.string(),
  fieldId: z.string(),
  functionName: z.string(),
  args: z.object({
    instructions: z.string(),
    data: z.array(z.unknown()),
  }),
});

// One mapping of a 0.12 settings listen to a traversal (`SettingsBecome`):
// whether its path names edges the module describes is judged at describe.
// The refusal texts are word for word those of `lf`'s manifest reader
// (settings_become.cases.json).
const KEY_OPS = ['eq', 'neq', 'in', 'contains', 'type'] as const;
const ALSO_ARRIVES_ON = 'listenSettingsBecome.alsoArrivesOn: expected paths of non-empty edge names, each at least one edge';

const settingsMapping = z.object({
  path: z.array(z.string().min(1, 'listenSettingsBecome.path: expected non-empty edge names')).min(1, 'listenSettingsBecome.path: expected at least one edge'),
  aliases: z.array(z.string().min(1, 'listenSettingsBecome.aliases: expected non-empty aliases')),
  paramFrom: z.string().min(1, 'listenSettingsBecome.paramFrom: expected a non-empty string').optional(),
  keys: z.record(
    z.string(),
    z.object({
      hop: z.number().int().nonnegative(),
      field: z.string().min(1, 'listenSettingsBecome.keys.field: expected a non-empty string').optional(),
      op: z.enum(KEY_OPS),
      values: z.record(z.string(), z.union([z.string(), z.boolean(), z.null()], { error: 'listenSettingsBecome.keys.values: expected each value spelled as a text, true, false or null' })).optional(),
      absent: z.union([z.string(), z.array(z.string())], { error: 'listenSettingsBecome.keys.absent: expected a text or a list of texts' }).optional(),
      absentField: z.string().min(1, 'listenSettingsBecome.keys.absentField: expected a non-empty string').optional(),
      lowercase: z.boolean({ error: 'listenSettingsBecome.keys.lowercase: expected true or false' }).optional(),
    }),
  ),
  fieldChange: z
    .object({
      hop: z.number().int().nonnegative(),
      field: z.string().min(1, 'listenSettingsBecome.fieldChange.field: expected a non-empty string'),
      becomes: z.string().min(1, 'listenSettingsBecome.fieldChange.becomes: expected a non-empty string'),
      current: z.string().min(1, 'listenSettingsBecome.fieldChange.current: expected a non-empty string'),
      previous: z.string().min(1, 'listenSettingsBecome.fieldChange.previous: expected a non-empty string'),
    })
    .optional(),
  changed: z.string({ error: 'listenSettingsBecome.changed: expected a non-empty string' }).min(1, 'listenSettingsBecome.changed: expected a non-empty string').optional(),
  alsoArrivesOn: z.array(z.array(z.string().min(1, ALSO_ARRIVES_ON), { error: ALSO_ARRIVES_ON }).min(1, ALSO_ARRIVES_ON), { error: ALSO_ARRIVES_ON }).optional(),
});

export const WireListenDeclarations = z.object({
  // A `byEvent` mapping is one more of the same, one level deep.
  listenSettingsBecome: settingsMapping
    .extend({ byEvent: z.record(z.string(), settingsMapping).optional() })
    .optional(),
  /** The release before which a host may have let only registered senders
   *  set a listen on this module off (`AdapterManifest.listensLimitedBefore`). */
  listensLimitedBefore: z.string().regex(/^\d+\.\d+\.\d+$/, 'listensLimitedBefore: expected a release (0.16.0)').optional(),
  /** Settings the module no longer reads (`AdapterManifest.retiredSettings`). */
  retiredSettings: z.array(z.object({ name: z.string().min(1), instead: z.string().min(1) })).optional(),
});

// ── Module declarations (within version 2: all optional) ─────────────────────
// What an installable module declares beyond its methods, so a host can do
// the module's housekeeping without knowing the module: which credential it
// needs and how that credential is connected and refreshed, how its
// provider's webhooks are signed, and what it wants run on a schedule. A
// server that declares none of them is the version-2 server it always was.

const DECLARED_NAME = /^[a-z][a-z0-9_]*$/;
const declaredName = (what: string) =>
  z.string().regex(DECLARED_NAME, `${what} must be ASCII lower case: a letter, then letters, digits or underscores`);

/** One field a credential holds, by the name it is stored and sent under. */
export const WireCredentialField = z.object({
  name: z.string().min(1),
  label: z.string().optional(),
  /** Absent means secret: kept out of logs, traces and error text. `false` is
   *  for a field that is safe to show, such as a workspace id. */
  secret: z.boolean().optional(),
  optional: z.boolean().optional(),
});

/** How an OAuth 2 credential is connected and refreshed. The host refreshes
 *  it with the standard refresh-token grant at `tokenUrl`; a module whose
 *  provider refreshes some other way implements `refreshCredential` instead. */
export const WireOAuth2Declaration = z.object({
  authorizeUrl: z.string().url(),
  tokenUrl: z.string().url(),
  scopes: z.array(z.string().min(1)).optional(),
  /** Where the client id and secret go on the token call: an HTTP Basic
   *  header (absent) or the form body. */
  clientAuth: z.enum(['basic', 'body']).optional(),
  pkce: z.boolean().optional(),
  /** Extra query parameters the provider's authorize page needs
   *  (`access_type: "offline"`, …). */
  authorizeParams: z.record(z.string(), z.string()).optional(),
});

/** One part of a `jwtBearer` token address, or a claim's value: fixed text,
 *  or a declared field's value. Data the host compares and copies. */
const WireTextOrField = z.union([z.object({ text: z.string() }).strict(), z.object({ field: z.string().min(1) }).strict()]);

/** Names no claim may have: a JavaScript host would drop or shadow a member of one of them, and a host that
 *  signs it would not send what the others sign. */
const CLAIM_NAMES_REFUSED: readonly string[] = ['__proto__', 'constructor', 'prototype'];

/** `claims`, refused before it is read when one of its members has such a name: a record would drop `__proto__`
 *  without a word, and the claim would be neither sent nor pinned. */
function withoutSpecialClaimNames<T extends z.ZodType>(claims: T) {
  return z.preprocess((value, ctx) => {
    const named = typeof value === 'object' && value !== null ? Reflect.ownKeys(value).find((name) => typeof name === 'string' && CLAIM_NAMES_REFUSED.includes(name)) : undefined;
    if (named !== undefined) ctx.issues.push({ code: 'custom', message: 'a claim may not be named __proto__, constructor or prototype', input: value });
    return value;
  }, claims);
}

/** How the host makes a `jwtBearer` credential's token (RFC 7523): it signs a
 *  statement with the `key` field and exchanges it at the token address.
 *  Every host leaves the key out of what it sends the module, listen-fire and
 *  the Node hosts alike (module-runtime/secrets/jwt_bearer.ts). The rules the host holds beyond this shape
 *  (which fields a claim or the address may name, the token address's host
 *  among the package's, the reserved headers and kept names) are listed in
 *  docs/contracts/adapter-protocol.md. */
export const WireJwtBearerDeclaration = z.object({
  /** The declared secret field holding the PEM private key. */
  key: z.string().min(1),
  algorithm: z.literal('RS256'),
  /** `aud`, `iat`, `exp` and `nbf` are the host's, never declared. */
  claims: withoutSpecialClaimNames(z.record(z.string(), z.union([z.object({ text: z.string() }).strict(), z.object({ field: z.string().min(1), optional: z.boolean().optional() }).strict()]))),
  /** What `aud` is set to, from the one address the statement is posted to. */
  audience: z.enum(['tokenAddress', 'tokenOrigin', 'tokenHost', 'none']),
  statementSeconds: z.number().int().min(1).max(3600),
  /** The first part is fixed text holding the whole origin, `https://host/`. */
  tokenAddress: z.array(WireTextOrField).min(1),
  statementIn: z.enum(['assertionForm', 'bearerHeader']),
  exchangeHeaders: z.record(z.string(), z.string()).optional(),
  answer: z
    .object({
      token: z.string().min(1),
      /** The answer's field holding seconds. */
      expiresIn: z.string().min(1).optional(),
      /** The answer's field holding an ISO time. */
      expiresAt: z.string().min(1).optional(),
      /** Other answer fields copied onto the credential and sent to the module. */
      keep: z.array(z.string().min(1)).optional(),
    })
    .refine((answer) => answer.expiresIn === undefined || answer.expiresAt === undefined, 'expected expiresIn or expiresAt, not both'),
});

/**
 * A credential the module needs. `static` is entered once and never refreshed
 * by the host (an API key, a bot token). `oauth2` is connected through the
 * provider's authorize page and holds `access_token`, `refresh_token` and
 * `expires_at` (an ISO time) besides the `fields` it lists. `jwtBearer`'s
 * token is made by the host from a key (adapter protocol 2.14): the module is
 * sent `access_token`, `expires_at` and the kept answer fields, and every
 * declared field but the key.
 */
export const WireCredentialDeclaration = z.discriminatedUnion('kind', [
  z.object({ name: declaredName('a credential name'), kind: z.literal('static'), fields: z.array(WireCredentialField) }),
  z.object({
    name: declaredName('a credential name'),
    kind: z.literal('oauth2'),
    fields: z.array(WireCredentialField),
    oauth2: WireOAuth2Declaration,
  }),
  z.object({
    name: declaredName('a credential name'),
    kind: z.literal('jwtBearer'),
    fields: z.array(WireCredentialField),
    jwtBearer: WireJwtBearerDeclaration,
  }),
]);
export type WireCredentialDeclarationShape = z.infer<typeof WireCredentialDeclaration>;

/** How a provider signs the webhooks it sends, one name per scheme the host
 *  verifies. `remote` is this protocol's own (`x-listen-fire-signature`). */
export const INBOUND_SIGNATURE_SCHEMES = [
  'hmac_sha256_hex',
  'airtable_mac',
  'attio',
  'affinity_hex_or_b64',
  'slack_v0',
  'telegram_secret_token',
  'remote',
] as const;
export const WireInboundSignatureScheme = z.enum(INBOUND_SIGNATURE_SCHEMES);
export type WireInboundSignatureSchemeShape = z.infer<typeof WireInboundSignatureScheme>;

/** A request the host answers itself before verifying a delivery: Slack's
 *  `url_verification`, which echoes its `challenge` unsigned. A name the host
 *  does not know is refused at parse rather than silently not answered. */
export const INBOUND_INTERCEPTS = ['slack_url_verification'] as const;
export const WireInboundIntercept = z.enum(INBOUND_INTERCEPTS);

const HEADER_NAME = /^[a-z0-9-]+$/;

/** Each scheme's signature header, as the host reads it when a declaration
 *  names none of its own. */
const SCHEME_SIGNATURE_HEADERS = [
  'x-hub-signature-256',
  'attio-signature',
  'x-airtable-content-mac',
  'x-affinity-webhook-signature',
  'x-slack-signature',
  'x-telegram-bot-api-secret-token',
  'x-listen-fire-signature',
];

/** What a header's name says may carry a credential. */
const CREDENTIAL_HEADER_WORDS = ['signature', 'secret', 'token', 'key', 'auth', 'hmac', 'password'];

/** Whether a header may carry a credential, so no kept request holds it:
 *  every scheme's signature header, any header whose name says it holds a
 *  signature, a secret, a token, a key, an authorization, an HMAC or a
 *  password, and the request's cookies. */
export function isCredentialHeader(name: string): boolean {
  return ['cookie', 'set-cookie'].includes(name) || CREDENTIAL_HEADER_WORDS.some((word) => name.includes(word)) || SCHEME_SIGNATURE_HEADERS.includes(name);
}

/** The fields of a request's body and query string that may carry a
 *  credential (Slack's legacy verification `token`), dropped before the
 *  request is kept: a JSON body's own members, a form's fields and the
 *  members of a JSON object a form field holds, and the query's
 *  parameters. None by default. */
const WireRedactFields = z.array(z.string().min(1, 'a field to drop is a non-empty name')).optional();

/** The headers the module's inbound handling reads besides the body, lower
 *  case: the only ones a delivery's kept request holds (for a replay), beside
 *  what the host reads itself under a declared scheme (the content type and
 *  the delivery id header). None by default. A header that may carry a
 *  credential (`isCredentialHeader`) is refused. */
const WireCaptureHeaders = z
  .array(
    z
      .string()
      .regex(HEADER_NAME, 'a header to keep is a lower-case header name')
      .refine((name) => !isCredentialHeader(name), 'a header that may carry a credential (a signature, a secret, a token, a key, authorization, an HMAC, a password or a cookie) is never kept'),
  )
  .optional();

const WireProviderKey = z.string().regex(/^[a-z][a-z0-9_-]*$/, 'providerKey must be ASCII lower case');

/** Who sets the secret deliveries are signed with. `installer` (the
 *  default): whoever installs the module sets it (`listen-fire connect` generates or
 *  asks for it). `provider`: the provider issues it when the webhook is
 *  registered (`ensureEventSubscription` returns it), so nobody is asked,
 *  and a registration that returns none is refused. */
const WireSecretIssuedBy = z.enum(['installer', 'provider']);

/**
 * How the provider's webhooks reach the module: through the host's door at
 * `/api/public/webhook-sync/<providerKey>/<subscription>`, verified by
 * `scheme` before `preprocessInbound` sees the body.
 */
export const WireSignedInboundDeclaration = z.object({
  /** The door's provider segment — for a built-in, today's key, so no
   *  subscription's URL changes. */
  providerKey: WireProviderKey,
  scheme: WireInboundSignatureScheme,
  /** The headers that may carry the signature, lower case, the first present
   *  one read. `slack_v0` also reads `x-slack-request-timestamp`, which the
   *  scheme fixes. */
  signatureHeaders: z
    .array(z.string().regex(HEADER_NAME, 'a signature header is a lower-case header name'))
    .min(1),
  intercepts: z.array(WireInboundIntercept).optional(),
  secretIssuedBy: WireSecretIssuedBy.optional(),
  /** The header carrying the provider's id for each delivery (GitHub's
   *  `x-github-delivery`), read by the host before the module sees the body:
   *  a redelivery under an id the host kept before is acked and runs nothing. */
  deliveryId: z.object({ header: z.string().regex(HEADER_NAME, 'a delivery id header is a lower-case header name') }).optional(),
  captureHeaders: WireCaptureHeaders,
  redactFields: WireRedactFields,
}).refine((declared) => !(declared.captureHeaders ?? []).some((name) => declared.signatureHeaders.includes(name)), {
  message: 'a header to keep is never one of its signature headers',
  path: ['captureHeaders'],
});

/**
 * The module checks its own inbound requests (`scheme: module`): the host
 * hands each request at its door, raw, to `checkInbound`, and sends what the
 * module answers. For a provider no declarative scheme fits (Mailgun's form
 * signature, Svix) or one that needs a handshake answered (Meta's GET).
 */
export const WireModuleCheckedInboundDeclaration = z.object({
  providerKey: WireProviderKey,
  scheme: z.literal('module'),
  secretIssuedBy: WireSecretIssuedBy.optional(),
  captureHeaders: WireCaptureHeaders,
  redactFields: WireRedactFields,
});

export const WireInboundDeclaration = z.discriminatedUnion('scheme', [WireSignedInboundDeclaration, WireModuleCheckedInboundDeclaration]);
export type WireSignedInboundDeclarationShape = z.infer<typeof WireSignedInboundDeclaration>;
export type WireInboundDeclarationShape = z.infer<typeof WireInboundDeclaration>;

/** The module is a polled source: the host calls `poll` every
 *  `intervalSeconds` per listen (a listen's own `every` overrides it). */
export const WirePollDeclaration = z.object({
  intervalSeconds: z.number().int().positive(),
});

/** Housekeeping the host runs every `intervalSeconds` per install, by
 *  `runPeriodic({ name })` (renewing a provider's expiring webhook, say). */
export const WirePeriodicDeclaration = z.object({
  name: declaredName('a periodic task name'),
  intervalSeconds: z.number().int().positive(),
});

/**
 * One plugin's checker surface (movement-lang's `PluginSpec`, minus the
 * package, which the declaration names once for all its plugins): the
 * arguments a call may write, their types, its effects, whether it may cost
 * money, and what it hands back. The checker reads it to type a call; the
 * engine reads it to bind one. Its type vocabulary is the checker's own, so
 * the inner shapes are the checker's to refuse.
 */
export const WirePluginSpec = z.object({
  args: z.array(z.string()),
  priced: z.boolean(),
  argTypes: z.record(z.string(), z.unknown()),
  requiredArgs: z.array(z.string()).optional(),
  effects: z.record(z.string(), z.unknown()).optional(),
  fedArgs: z.array(z.object({ name: z.string(), required: z.literal(true).optional() })).optional(),
  fedByExtraction: z.literal(true).optional(),
  output: z.record(z.string(), z.unknown()).optional(),
  /** What the plugin does, in its author's words: shown when an author hovers a call. */
  description: z.string().optional(),
  /** Same arguments, same answer, until the host says otherwise: what lets a
   *  call stand where only a pure expression may (a listen's filter). Absent
   *  ⇒ not pure. */
  pure: z.boolean().optional(),
  /** How long a host may keep a pure plugin's answer. Only a pure plugin
   *  declares one. */
  maxAgeSeconds: z.number().int().positive().optional(),
}).superRefine((spec, ctx) => {
  if (spec.maxAgeSeconds !== undefined && spec.pure !== true) {
    ctx.addIssue({
      code: z.ZodIssueCode.custom,
      path: ['maxAgeSeconds'],
      message: "a plugin's 'maxAgeSeconds' is the age of a pure plugin's answer: declare 'pure: true' with it",
    });
  }
});
export type WirePluginSpecShape = z.infer<typeof WirePluginSpec>;

/**
 * The plugins a module serves, imported by a program as one package
 * (``import { `@lf/web` as web } from plugins``, then `web.fetchUrl(…)`).
 * `package` is the tag, matched exactly and never parsed. Each plugin's
 * `name` is its registered name (`fetch-url`); a program calls it by the
 * camel-case of that name.
 */
export const WirePluginsDeclaration = z.object({
  package: z.string().min(1),
  plugins: z
    .array(
      z.object({
        name: z.string().regex(/^[a-z][a-z0-9_-]*$/, 'a plugin name is ASCII lower case: a letter, then letters, digits, dashes or underscores'),
        spec: WirePluginSpec,
      }),
    )
    .min(1),
});
export type WirePluginsDeclarationShape = z.infer<typeof WirePluginsDeclaration>;

/** What a module is: an adapter (a system movements read and write), a
 *  plugin package (functions movements call), or a core service filling one
 *  of the host's slots. Absent: an adapter, or a plugin package when it
 *  declares `plugins`. */
export const MODULE_KINDS = ['adapter', 'plugin', 'core'] as const;
export const WireModuleKind = z.enum(MODULE_KINDS);
export type WireModuleKindShape = z.infer<typeof WireModuleKind>;

/** The host's core services a `core` module can fill. Each slot's contract
 *  is its family's contract suite (the run host's store cases for `store`,
 *  and so on); the host names one module per slot, and every slot has a
 *  default module but `browser`, which the platform's api image fills with Chromium and every
 *  other host leaves empty (a module asking for a page is refused by name),
 *  and `wake`, which stays empty unless named (nobody is told work is due;
 *  a scheduled worker finds it), and `ocr`, which stays empty unless named
 *  (a scanned file is refused, saying the slot is empty). `secrets` is
 *  where credentials are kept (`listen-fire`'s default: its secrets file); a secrets
 *  module's own settings come from the environment or that file, never
 *  from itself. `movements` answers the project's movement files by name
 *  (`listen-fire`'s default: the movements folder); its module's own settings come
 *  from the same two places. */
export const CORE_SLOTS = ['models', 'judge', 'store', 'files', 'limiter', 'browser', 'wake', 'ocr', 'secrets', 'movements'] as const;
export const WireCoreSlot = z.enum(CORE_SLOTS);
export type WireCoreSlotShape = z.infer<typeof WireCoreSlot>;

/** One construction argument the install supplies (an Airtable `base`, a
 *  Sheets `spreadsheet`): asked for when the module is set up (`listen-fire connect`,
 *  the platform's install screen) and sent on every request (`settings`). */
export const WireModuleSetting = z.object({
  name: declaredName('a setting name'),
  label: z.string().optional(),
  /** Kept out of logs and traces; false unless said. */
  secret: z.boolean().optional(),
  optional: z.boolean().optional(),
  /** The setting's value is a URL whose host and port a module that fills a role may connect to
   *  (`lf:module/net`); `defaultPort` is the port of a URL that names none. */
  address: z.object({ defaultPort: z.number().int().min(1).max(65535) }).optional(),
});
export type WireModuleSettingShape = z.infer<typeof WireModuleSetting>;

/** What a declared limit is counted per: the credential a call is made as
 *  (one user's grant), the module across every install of it on the host,
 *  one install of it, or one team's installs. */
export const LIMIT_SCOPES = ['credential', 'module', 'install', 'team'] as const;
export const WireLimitScope = z.enum(LIMIT_SCOPES);
export type WireLimitScopeShape = z.infer<typeof WireLimitScope>;

/** A duration, a whole number and its unit: `500ms`, `10s`, `1m`, `1h`, `1d`. */
export const WireLimitDuration = z.string().regex(/^[1-9][0-9]*(ms|s|m|h|d)$/, 'a duration: a whole number and ms, s, m, h or d');

/** Why `burst` cannot size the bucket of a limit of `calls`, or undefined
 *  when it can: a whole number, at least 1, beside `calls`, and leaving at
 *  least one call of refill in a window (`burst` ≤ 95% of `calls` − 1). Every
 *  reader and every limiter answers by this rule; it is reckoned in whole
 *  numbers, so none disagrees at the edge. */
export function burstRefusal(limit: { calls?: number; burst?: unknown }): string | undefined {
  const { calls, burst } = limit;
  if (burst === undefined) return undefined;
  if (calls === undefined) return 'burst: goes with `calls` and `per`';
  // A whole number past the safe integers is still read as one, so it is refused as above the
  // most, as listen-fire's reader (a u64) refuses it; the value is shown as JSON, as there.
  if (typeof burst !== 'number' || !Number.isInteger(burst) || burst < 1 || burst >= 2 ** 64) return `burst: expected a whole number above 0, got ${JSON.stringify(burst)}`;
  if (!Number.isSafeInteger(calls) || calls < 1) return `calls: expected a whole number above 0, got ${calls}`;
  const most = (95n * BigInt(calls) - 100n) / 100n;
  if (most < 1n) return `burst: a limit of 1 or 2 calls takes no burst, and this one has ${calls}`;
  if (BigInt(burst) > most) return `burst: ${burst} is above ${most}, the most a limit of ${calls} calls takes (95% of calls, less one)`;
  return undefined;
}

/** One limit the provider puts on calls, declared so the host's limiter
 *  slot can keep to it: at most `calls` per `per`, and at most `concurrent`
 *  at once, counted per `scope`. The declaration describes the provider, not
 *  a limiter: the host's limiter (in process, or a shared one) reads it from
 *  each request, so no limiter needs the manifest. */
export const WireDeclaredLimit = z
  .object({
    scope: WireLimitScope,
    calls: z.number().int().positive().optional(),
    per: WireLimitDuration.optional(),
    /** How many calls may go at once: the token bucket's size. Absent, a
     *  quarter of 95% of `calls` (`burstRefusal` says what it may be). */
    burst: z.number().optional(),
    concurrent: z.number().int().positive().optional(),
  })
  .superRefine((limit, ctx) => {
    if ((limit.calls === undefined) !== (limit.per === undefined)) {
      ctx.addIssue({ code: 'custom', message: '`calls` and `per` go together' });
    }
    const refusal = burstRefusal(limit);
    if (refusal !== undefined) ctx.addIssue({ code: 'custom', message: refusal });
    if (limit.calls === undefined && limit.concurrent === undefined) {
      ctx.addIssue({ code: 'custom', message: 'a limit declares `calls` and `per`, or `concurrent`, or both' });
    }
  });
export type WireDeclaredLimitShape = z.infer<typeof WireDeclaredLimit>;

export const WireModuleDeclarations = z.object({
  kind: WireModuleKind.optional(),
  /** The slot a `core` module fills; only with `kind: core`. */
  slot: WireCoreSlot.optional(),
  settings: z.array(WireModuleSetting).optional(),
  /** The module asks the host's models (`POST …/models`, the models slot). */
  hostModels: z.boolean().optional(),
  /** The module asks the host's limits door before each request to its
   *  provider (`HostLimitRequest`), so its `limits` count those requests,
   *  retries included; a host that hands it the door counts no call itself. */
  hostLimits: z.boolean().optional(),
  credentials: z.array(WireCredentialDeclaration).optional(),
  inbound: WireInboundDeclaration.optional(),
  poll: WirePollDeclaration.optional(),
  periodic: z.array(WirePeriodicDeclaration).optional(),
  plugins: WirePluginsDeclaration.optional(),
  /** The provider's limits on calls (an adapter's API, a models provider's). */
  limits: z.array(WireDeclaredLimit).optional(),
});
export type WireModuleDeclarationsShape = z.infer<typeof WireModuleDeclarations>;

/** A declaration and the method that answers it go together: a host would
 *  otherwise schedule a call nobody answers, or never schedule one that is
 *  answered. */
export function refuseUnpairedDeclarations(
  manifest: WireModuleDeclarationsShape & { methods: string[] },
  ctx: z.RefinementCtx,
): void {
  const lists = new Set(manifest.methods);
  const pair = (declared: boolean, method: string, declaration: string) => {
    if (declared && !lists.has(method)) {
      ctx.addIssue({ code: 'custom', path: ['methods'], message: `declares \`${declaration}\` but does not list \`${method}\` in methods` });
    } else if (!declared && lists.has(method)) {
      ctx.addIssue({ code: 'custom', path: [declaration], message: `lists \`${method}\` in methods but declares no \`${declaration}\`` });
    }
  };
  pair(manifest.poll !== undefined, 'poll', 'poll');
  pair((manifest.periodic ?? []).length > 0, 'runPeriodic', 'periodic');
  pair(manifest.plugins !== undefined, 'invokePlugin', 'plugins');
  pair(manifest.inbound?.scheme === 'module', 'checkInbound', 'inbound');
  // Refreshing is optional for a declared credential (the host refreshes an
  // OAuth 2 one itself), but there is nothing to refresh without one.
  if (lists.has('refreshCredential') && (manifest.credentials ?? []).length === 0) {
    ctx.addIssue({ code: 'custom', path: ['credentials'], message: 'lists `refreshCredential` in methods but declares no `credentials`' });
  }
  const unique = (names: string[], path: string) => {
    const seen = new Set<string>();
    for (const name of names) {
      if (seen.has(name)) ctx.addIssue({ code: 'custom', path: [path], message: `\`${name}\` is declared twice` });
      seen.add(name);
    }
  };
  if (manifest.kind === 'core' && manifest.slot === undefined) {
    ctx.addIssue({ code: 'custom', path: ['slot'], message: 'declares `kind: core` but names no `slot`' });
  } else if (manifest.kind !== 'core' && manifest.slot !== undefined) {
    ctx.addIssue({ code: 'custom', path: ['slot'], message: 'names a `slot` but is not `kind: core`' });
  }
  unique((manifest.credentials ?? []).map((credential) => credential.name), 'credentials');
  unique((manifest.settings ?? []).map((setting) => setting.name), 'settings');
  unique((manifest.periodic ?? []).map((task) => task.name), 'periodic');
  unique((manifest.plugins?.plugins ?? []).map((plugin) => plugin.name.replace(/-/g, '_')), 'plugins');
}

/** What listen-fire's manifest read says of a `resendWindowSeconds` that is
 *  not a positive whole number (crates/lf `WireManifest::read`), word for word. */
const RESEND_WINDOW_REFUSAL = 'expected a positive whole number';

/** A manifest still declaring a key 0.13 retired is refused by name, as
 *  listen-fire's describe refuses it, rather than stripped: the module would
 *  otherwise lose what it declared without a word. */
function refuseRetiredManifestKeys(input: unknown, ctx: z.RefinementCtx): unknown {
  if (typeof input !== 'object' || input === null) return input;
  const named = 'adapterType' in input && typeof input.adapterType === 'string' ? input.adapterType : 'the module';
  const refusal = retiredEntryKey(named, input, RETIRED_MANIFEST_KEYS);
  const key = RETIRED_MANIFEST_KEYS.find((retired) => retired in input);
  if (refusal !== undefined && key !== undefined) ctx.addIssue({ code: 'custom', path: [key], message: refusal });
  return input;
}

const WireManifestFields = z.object({
  ...WireListenDeclarations.shape,
  ...WireModuleDeclarations.shape,
  protocolVersion: WireManifestProtocolVersion,
  protocolMinor: WireManifestProtocolMinor,
  adapterType: z.string(),
  supportedTriggers: z.array(z.string()),
  // Whole-adapter capability (mirrors `Adapter.runtimeCapabilities()`):
  // can the source traverse incoming edges, carry edge properties, expose
  // resources? Per-edge / per-field capability rides `describe()`, not here.
  runtimeCapabilities: z.object({
    traversal: z.object({
      incoming: z.boolean(),
      edgeProperties: z.boolean(),
    }),
    resources: z.boolean(),
  }),
  // Protocol method names the server actually implements — lets the client
  // gate the optional methods (prune absent ones so the engine's
  // `if (adapter.method)` capability checks see `undefined`).
  methods: z.array(z.string()),
  // Static config for the engine's generic `resolvePositionTypeId`: the
  // adapter's webhook/synthetic event type. Pure config, declared in the
  // manifest rather than answered by an RPC.
  webhookEventTypeId: z.string().optional(),
  /** What the adapter is, in one or two sentences: shown when an author hovers it. */
  description: z.string().optional(),
  /** The adapter names this module takes the place of (`AdapterManifest.replaces`). */
  replaces: z.array(z.string().min(1), { error: 'replaces: expected an array of adapter names' }).optional(),
  /** Construction args that pin an entry position (an Airtable `base`): a host
   *  describes the module once per value a program constructs it with, and
   *  sends the value as the request's `settings`. */
  positionArgs: z
    .array(z.object({ name: z.string().min(1), optionsFrom: z.string().min(1), label: z.string().optional() }))
    .optional(),
  /** The schema comes from the connected account (Airtable's tables, a
   *  spreadsheet's tabs), so describing it needs a credential and costs
   *  upstream calls. Absent: the schema is the module's own and describing is
   *  free. `listen-fire modules show` says which. */
  introspectedSchema: z.boolean().optional(),
  /** How long, in seconds, the provider may re-send an arrival it already
   *  sent: a repeat inside it is dropped by identity. A default lf.yaml
   *  overrides per connection. */
  resendWindowSeconds: z.number(RESEND_WINDOW_REFUSAL).int(RESEND_WINDOW_REFUSAL).positive(RESEND_WINDOW_REFUSAL).optional(),
}).superRefine(refuseUnpairedDeclarations);
export const WireManifestResult = z.preprocess(refuseRetiredManifestKeys, WireManifestFields);
export type WireManifestResultShape = z.infer<typeof WireManifestResult>;

// ── Streaming page shapes ────────────────────────────────────────────────────

export const RelatedPage = z.object({
  items: z.array(WireRelatedResult),
  nextCursor: z.unknown().optional(),
  more: z.literal(true).optional(),
});
export type RelatedPageShape = z.infer<typeof RelatedPage>;

// ── Event seams (preprocessInbound / listEventTypes) ─────────────────────────

export const WireDiscriminableEvent = z.object({
  payload: z.unknown().optional(),
  /** The provider's own id for this occurrence: a host that sees one key
   *  twice (a redelivery, an overlapping poll) runs it once. */
  idempotencyKey: z.string().min(1).optional(),
  externalId: z.string().optional(),
  tag: z.string().optional(),
  actor: WireActor.optional(),
  occurredAt: z.string().optional(),
  changeType: z.enum(['create', 'update', 'delete']).optional(),
  eventType: z.string().optional(),
  recordType: z.string().optional(),
  changedFields: z.array(z.string()).optional(),
});

/** The most items one push to either host door may carry; a larger set is
 *  split by its sender. */
export const ADAPTER_DOOR_MAX_BATCH = 1000;

// ── Arrivals (adapter protocol 2.5 and 2.6; `arrivals.ts`) ──────────────────────

/** One landing along a listenable edge: its fields, read back through the
 *  module's own `getFieldValue` for `recordType`, and the fields it could
 *  not read (2.6 `unknown`). */
export const WireAwaitLanding = z.object({
  recordId: z.string().optional(),
  recordType: z.string().optional(),
  fields: z.record(z.string(), z.unknown()),
  unknown: z.array(z.string().min(1)).optional(),
});

export const WireAwaitHead = z.object({
  recordId: z.string(),
  headData: z.record(z.string(), z.unknown()).optional(),
  recordType: z.string().optional(),
});

export const WireAwaitKey = z.union([z.object({ key: z.string().min(1) }), z.object({ gone: z.literal(true) })]);

/** One arrival a module reports: on a delivery's acceptance, or at the
 *  `wake` door. An arrival names its identity; a gone one names none. From
 *  2.6 an arrival on a root edge names no key, and one may carry its parents,
 *  what it is about, the listen it is not for, whether its module took the
 *  listen's filter and when it happened at its provider (`arrivals.ts`). */
export const WireArrival = z.union([
  z.object({
    edge: z.string().min(1),
    key: z.string().min(1).optional(),
    identity: z.string().min(1),
    version: z.string().optional(),
    landing: WireAwaitLanding,
    parents: z.array(WireAwaitLanding.nullable()).optional(),
    about: z.object({ recordType: z.string().min(1), externalId: z.string().min(1) }).optional(),
    notFor: z.string().min(1).optional(),
    takenApplied: z.boolean().optional(),
    occurredAt: z.string().min(1).optional(),
  }),
  z.object({ edge: z.string().min(1), key: z.string().min(1), gone: z.literal(true) }),
]);
export type WireArrivalShape = z.infer<typeof WireArrival>;

/** A poll of one listenable edge (adapter protocol 2.6), made once for every
 *  listen on the same connection, edge, filter and scope. `filter` is the part
 *  of the listens' WHERE on the edge that the module takes (an Expression, as
 *  a hop's `where` is), `scope` the record the edge hangs off when the host
 *  resolved it, `cursor` what the previous poll answered (absent the first
 *  time). */
export const WirePollEdgeInput = z.object({
  edge: z.string().min(1),
  filter: z.unknown().optional(),
  scope: z.string().min(1).optional(),
  cursor: z.unknown().optional(),
});
export type WirePollEdgeInputShape = z.infer<typeof WirePollEdgeInput>;
/** What arrived on the edge since `cursor`, and the cursor to hand back next
 *  time. An arrival says `takenApplied: true` only when the module applied
 *  `filter` to it; otherwise the host checks the whole filter itself.
 *  `pollAgainAt` (2.7), an ISO instant, is when the edge is next worth
 *  polling: a host speaking 2.7 polls it then when that is sooner than its
 *  interval (cron's next tick). */
export const WirePollEdgeResult = z.object({
  arrivals: z.array(WireArrival),
  cursor: z.unknown().optional(),
  pollAgainAt: z.string().min(1).optional(),
});
export type WirePollEdgeResultShape = z.infer<typeof WirePollEdgeResult>;

/** What the wake door says to a push naming keys: adapter protocol 2.5
 *  reports what arrived, and the host wakes the waits it answers. */
export const WAKE_KEYS_RETIRED =
  'a wake names what arrived from adapter protocol 2.5: send `arrivals`, not `keys` (docs/contracts/adapter-protocol.md, Reporting arrivals)';

/** What a module pushes to the host's `wake` door: what arrived (1 to 1,000).
 *  A push naming `keys` is refused, by name, before anything else is read. */
export const AdapterWakeBody = z.object({
  keys: z.never({ error: WAKE_KEYS_RETIRED }).optional(),
  arrivals: z.array(WireArrival).min(1).max(ADAPTER_DOOR_MAX_BATCH),
});

/** One request at a module-checked inbound door, as it arrived. */
export const WireInboundRequest = z.object({
  method: z.string().min(1),
  /** The path, still percent-encoded, without its query. */
  path: z.string(),
  /** What follows the `?`, or empty. */
  query: z.string(),
  /** Lower-case names, each with its first value. */
  headers: z.record(z.string(), z.string()),
  /** The exact bytes that arrived, base64. */
  body: z.string(),
});
export type WireInboundRequestShape = z.infer<typeof WireInboundRequest>;

export const WireCheckInboundInput = z.object({
  request: WireInboundRequest,
  /** The key the subscription holds, when it holds a usable one (present,
   *  not blank, not the placeholder before registration). */
  secret: z.string().optional(),
  /** Whatever the previous accepted request returned as `checkpoint`. */
  checkpoint: z.unknown().optional(),
  /** Adapter protocol 2.6: the host re-runs a request it kept itself
   *  (`listen-fire listens replay`), not one that arrived. A module that
   *  verifies its requests (a signature, a timestamp window) skips that
   *  check; the host vouches for the request. The host sets it from nothing
   *  a sender controls and never for a request that arrived, so a module
   *  that reads it from anywhere else (a header, the body) reads a forgery. */
  replayed: z.boolean().optional(),
});
export type WireCheckInboundInputShape = z.infer<typeof WireCheckInboundInput>;

/** What the module decided about one request. `accepted`: it came from the
 *  provider; its events and what arrived on listenable edges. `refused`: it did not
 *  (the host answers `status`, 401 by default, with `signature_invalid`).
 *  `reply`: answer exactly this and run nothing (a handshake). */
export const WireInboundCheck = z.discriminatedUnion('outcome', [
  z.object({
    outcome: z.literal('accepted'),
    events: z.array(WireDiscriminableEvent),
    /** What landed on listenable edges, as the request reports it (2.5). */
    arrivals: z.array(WireArrival).optional(),
    checkpoint: z.unknown().optional(),
    /** The provider's id for this delivery: a redelivery under an id the
     *  host kept before is acked and runs nothing. */
    deliveryId: z.string().min(1).optional(),
    /** What the door answers once the delivery is kept, in place of its own
     *  acknowledgement (a page saying an answer was recorded). */
    reply: z
      .object({ status: z.number().int().min(200).max(299), text: z.string().optional(), html: z.string().optional(), json: z.unknown().optional() })
      .optional(),
  }),
  z.object({
    outcome: z.literal('refused'),
    status: z.number().int().min(400).max(499).optional(),
  }),
  z.object({
    outcome: z.literal('reply'),
    status: z.number().int().min(200).max(599),
    /** Sent as `text/plain`; `html` as `text/html` (a page the module
     *  serves at its door); `json` as `application/json`; none, empty. */
    text: z.string().optional(),
    html: z.string().optional(),
    json: z.unknown().optional(),
  }),
]);
export type WireInboundCheckShape = z.infer<typeof WireInboundCheck>;

/** The models door a module declaring `hostModels` calls
 *  (`POST {host}/api/public/adapter/{adapterType}/models`, authenticated as
 *  the push doors are): one model call, made by the host's models slot.
 *  `schema` (a JSON schema) asks for the reply as data, by one forced tool
 *  call named `toolName`. */
export const HostModelRequest = z.object({
  label: z.string().min(1),
  system: z.string(),
  userMessage: z.string(),
  model: z.string().optional(),
  effort: z.enum(['low', 'medium', 'high']).optional(),
  schema: z.record(z.string(), z.unknown()).optional(),
  toolName: z.string().optional(),
  toolDescription: z.string().optional(),
  /** The run the call is made for, when it is made inside one: a host's usage rows attribute the call to it. */
  runId: z.string().optional(),
  /** What the run may still spend when the ask is made (the call's budget less what its earlier asks cost): the host refuses an ask past it. Absent: no budget to hold the ask to. */
  budget: WireBudget.optional(),
});
export type HostModelRequestShape = z.infer<typeof HostModelRequest>;

/** The tokens a model call spent: what a run's usage reports, beside its cost. */
export const WireModelUsage = z.object({
  inputTokens: z.number().int().nonnegative(),
  outputTokens: z.number().int().nonnegative(),
  cacheReadTokens: z.number().int().nonnegative().optional(),
  cacheCreationTokens: z.number().int().nonnegative().optional(),
});
export type WireModelUsageShape = z.infer<typeof WireModelUsage>;

/** The models door's answer: the text (or `data`, for a `schema` request),
 *  what it cost, and the tokens it spent. The door bills nothing to a run itself: the module adds
 *  `cost` to the `cost` of the response whose work asked it, so the run that
 *  made that call is charged. */
export const HostModelAnswer = z.object({
  text: z.string(),
  data: z.unknown().optional(),
  cost: z.array(WireCostLine),
  usage: WireModelUsage.optional(),
});
export type HostModelAnswerShape = z.infer<typeof HostModelAnswer>;

/** The models door's refusal of an ask past its budget, in the host contract's priced shape. */
export const HostModelBudgetRefusal = z.object({ error: z.object({ kind: z.literal('budget'), message: z.string() }), cost: z.array(WireCostLine) });
export type HostModelBudgetRefusalShape = z.infer<typeof HostModelBudgetRefusal>;

/** What the models door answers an ask that may carry a budget. */
export const HostModelPricedAnswer = z.union([HostModelAnswer, HostModelBudgetRefusal]);
export type HostModelPricedAnswerShape = z.infer<typeof HostModelPricedAnswer>;

/** The models door's answer to a component that fills the judge role (`lf:module/host-models`): no
 *  `cost`. The host charges each call it makes there to the run whose judgment asked it, so a judge
 *  handed its cost could report it again on its own answer. */
export const HostDoorModelAnswer = HostModelAnswer.omit({ cost: true });
export type HostDoorModelAnswerShape = z.infer<typeof HostDoorModelAnswer>;

/** One question at the limits door a call handed the module (`hostLimits`
 *  on the request: `POST {url}`, `Authorization: Bearer {ticket}`): may I
 *  send a request to my provider now; I am done with that permit; the
 *  provider answered "too many requests" and asked for this much quiet. The
 *  host answers from its limiter slot under the limits the module declared,
 *  counted by the caller it resolved for the call; the module sees no counter. */
export const HostLimitRequest = z.discriminatedUnion('op', [
  z.object({ op: z.literal('acquire') }),
  z.object({ op: z.literal('release'), permit: z.string().min(1) }),
  // Any value that names a wait: the host's door reads it as every named wait is read
  // (module-runtime's `namedWait`), and answers one that names none, absent or null, a bad request.
  z.object({
    op: z.literal('throttle'),
    retryAfterMs: z.unknown().refine((wait) => wait !== undefined && wait !== null, 'a throttle names its wait'),
  }),
]);
export type HostLimitRequestShape = z.infer<typeof HostLimitRequest>;

/** The door's answer to `acquire`. It never waits: `wait` says when to ask
 *  again. `release` and `throttle` answer `{}`. */
export const HostLimitGrant = z.discriminatedUnion('outcome', [
  z.object({ outcome: z.literal('granted'), permit: z.string().min(1) }),
  z.object({ outcome: z.literal('wait'), retryAfterMs: z.number().int().nonnegative() }),
]);
export type HostLimitGrantShape = z.infer<typeof HostLimitGrant>;

export const WireEventType = z.object({
  tag: z.string(),
  positionType: z.string(),
  match: z
    .object({
      path: z.string(),
      equals: z.union([z.string(), z.array(z.string())]),
    })
    .optional(),
});

// ── Event subscriptions (mirror `EnsureEventSubscriptionInput` & co.) ───────

export const WireEventSubscriptionRegistration = z.object({
  externalId: z.string().optional(),
  secret: z.string().optional(),
  /** When the source lets the subscription lapse unless it is refreshed (an
   *  ISO time); absent for one that never expires. */
  expiresAt: z.string().optional(),
});

export const WireRefreshEventSubscriptionInput = z.object({
  externalId: z.string(),
  scope: z.record(z.string(), z.string()).optional(),
});

/** A refreshed subscription: when it now expires. */
export const WireEventSubscriptionRefresh = z.object({
  expiresAt: z.string().optional(),
});

export const WireRemoveEventSubscriptionInput = z.object({
  callbackUrl: z.string(),
  externalId: z.string().optional(),
  scope: z.record(z.string(), z.string()).optional(),
});

/** What every call about a subscription for one listenable edge's arrivals
 *  says it is for (adapter protocol 2.6): made once for every listen on the
 *  same connection, edge, filter and scope, when the edge declares
 *  `delivery: connection` or `scope`. `filter` is the part of the listens'
 *  WHERE on the edge the module takes, `scope` the record the edge hangs off
 *  when the listens watch it under one. */
const WireEdgeSubscription = {
  edge: z.string().min(1),
  filter: z.unknown().optional(),
  scope: z.string().min(1).optional(),
};

export const WireEnsureEdgeSubscriptionInput = z.object({
  ...WireEdgeSubscription,
  callbackUrl: z.string(),
  current: z.object({ externalId: z.string().optional() }).optional(),
});

export const WireRemoveEdgeSubscriptionInput = z.object({
  ...WireEdgeSubscription,
  callbackUrl: z.string(),
  externalId: z.string().optional(),
});

export const WireRefreshEdgeSubscriptionInput = z.object({
  ...WireEdgeSubscription,
  externalId: z.string(),
});

// ── Plugins (invokePlugin) ───────────────────────────────────────────────────

/** A file a plugin made: its bytes (base64, since bytes do not ride the
 *  envelope) and what to call it. The host stores it and puts the file it
 *  made at the `data` field of the same name. */
export const WirePluginFile = z.object({
  name: z.string().optional(),
  contentType: z.string().optional(),
  base64: z.string(),
});
export type WirePluginFileShape = z.infer<typeof WirePluginFile>;

export const WirePluginResult = z.object({
  text: z.string().optional(),
  data: z.record(z.string(), z.unknown()).optional(),
  records: z.array(z.record(z.string(), z.unknown())).optional(),
  outcome: z.string().optional(),
  costMicrodollars: z.number().int().nonnegative().optional(),
  /** Files made by the plugin, by the `data` field each becomes. */
  files: z.record(z.string(), WirePluginFile).optional(),
  /** Things the run's author should know, each shown as a warning on the run. */
  warnings: z.array(z.string()).optional(),
});
export type WirePluginResultShape = z.infer<typeof WirePluginResult>;

// ── Method registry ──────────────────────────────────────────────────────────
// One entry per protocol method, each describing its params + result schema.
// The client and server share this; adding a method is one entry. The server
// validates every request's params against its entry before dispatch (a
// mismatch answers `bad_request` naming the method and the offending path);
// the client validates every result.

export const METHODS = {
  manifest: {
    params: z.object({}),
    result: WireManifestResult,
  },
  listEntryPoints: {
    params: z.object({}),
    result: z.array(WireSchemaEntryPoint),
  },
  describe: {
    params: z.object({ typeId: z.string() }),
    result: WireSchemaTypeDescriptor.nullable(),
  },
  // The meta-graph walk. OPTIONAL (see `OPTIONAL_REMOTE_METHODS`): a server
  // that doesn't advertise it is pruned client-side and callers fall back to
  // `describe`. It arrives as a NEW NAME rather than a `position` param on
  // `describe` deliberately — a server that accepted a position and ignored it
  // would be indistinguishable from one honouring it, and the caller would get
  // a plausible type-wide descriptor either way. Presence in `methods[]` is a
  // checkable signal; a silently-ignored param is not.
  edgesFrom: {
    params: z.object({ position: WireSourcePosition, cursor: z.unknown().optional() }),
    result: WireEdgesFromResult.nullable(),
  },
  resolveEntity: {
    params: WireResolveEntityInput,
    result: WireResolveEntityResult,
  },
  getFieldValue: {
    params: WireGetFieldValueInput,
    result: z.unknown(),
  },
  getRelated: {
    params: WireGetRelatedInput,
    result: z.array(WireRelatedResult),
  },
  iterateRelated: {
    params: WireGetRelatedInput.extend({ cursor: z.unknown().optional() }),
    result: RelatedPage,
  },
  // One bounded page of a traversal: the server returns `nextCursor` while
  // more remain and the client echoes it back. Preferred over `iterateRelated`
  // when advertised. A server whose adapter can only stream answers one page
  // with no `nextCursor` (the reference kit caps it at 1,000 items).
  iterateRelatedPage: {
    params: WireGetRelatedInput.extend({ cursor: z.unknown().optional() }),
    result: RelatedPage,
  },
  preprocessInbound: {
    params: z.object({ raw: z.unknown(), checkpoint: z.unknown().optional() }),
    result: z.object({
      events: z.array(WireDiscriminableEvent),
      // What landed on listenable edges, as the delivery reports it (2.5).
      arrivals: z.array(WireArrival).optional(),
      checkpoint: z.unknown().optional(),
    }),
  },
  listEventTypes: {
    params: z.object({}),
    result: z.array(WireEventType),
  },
  createRecord: {
    params: WireWriteInput,
    result: WireWriteResult,
  },
  updateRecord: {
    params: WireUpdateInput,
    result: WireUpdateResult,
  },
  deleteRecord: {
    params: WireDeleteInput,
    result: WireDeleteResult,
  },
  linkRecords: {
    params: WireLinkRecordsInput,
    result: z.object({ created: z.boolean(), warnings: WireWriteWarnings }),
  },
  unlinkRecords: {
    params: WireLinkRecordsInput,
    result: z.object({ removed: z.boolean(), warnings: WireWriteWarnings }),
  },
  // An edge's (WireEnsureEdgeSubscriptionInput, 2.6). Removing and
  // refreshing one also take the form a 0.12 settings listen's webhook was
  // registered in, told apart by `edge`, so a host can remove it.
  ensureEventSubscription: {
    params: WireEnsureEdgeSubscriptionInput,
    // `null` is the documented no-op: nothing was registered.
    result: WireEventSubscriptionRegistration.nullable(),
  },
  removeEventSubscription: {
    params: z.union([WireRemoveEdgeSubscriptionInput, WireRemoveEventSubscriptionInput]),
    result: z.null(),
  },
  // Adapter protocol 2.4: extend a subscription the source would let lapse.
  refreshEventSubscription: {
    params: z.union([WireRefreshEdgeSubscriptionInput, WireRefreshEventSubscriptionInput]),
    result: WireEventSubscriptionRefresh.nullable(),
  },
  // Adapter protocol 2.5: the key each head's listenable edge is waited on
  // under, in the order of `heads`, read off the heads alone.
  awaitKeys: {
    params: z.object({ edge: z.string().min(1), heads: z.array(WireAwaitHead) }),
    result: z.array(WireAwaitKey),
  },
  readRecord: {
    params: WireReadInput,
    result: z.record(z.string(), z.unknown()).nullable(),
  },
  translateFilter: {
    params: WireTranslateFilterInput,
    result: WireFilterTranslationResult,
  },
  getDedupRules: {
    params: WireGetDedupRulesInput,
    result: WireDedupRules.nullable(),
  },
  describeOpaqueId: {
    params: WireDescribeOpaqueIdInput,
    result: z.string().nullable(),
  },
  resolveFileRef: {
    params: z.object({ ref: WireFileRef }),
    // Remote adapters serve bytes by URL; the client fetches. The answer is a
    // URL the client turns into a stream — bytes never cross the envelope. A
    // file with no URL to give answers `method_not_implemented`.
    result: z.object({ url: z.string(), contentType: z.string().optional() }),
  },
  invokeFieldFunction: {
    params: WireInvokeFieldFunctionInput,
    result: z.unknown(),
  },
  // Module methods (within version 2; each paired with its manifest
  // declaration, see `refuseUnpairedDeclarations`).
  // One solicited pull of a listenable edge, polled once for every listen
  // on it (WirePollEdgeInput, 2.6). It answers `arrivals`, and the `cursor`
  // to hand back next time.
  poll: {
    params: WirePollEdgeInput,
    result: WirePollEdgeResult,
  },
  // Refresh the request's `credential` when the host's own OAuth 2 refresh
  // does not fit the provider. The host serialises it per credential. The
  // answer is the changed fields, which the host writes back.
  refreshCredential: {
    params: z.object({}),
    result: z.object({ fields: WireCredentialFields }),
  },
  // One request at the module's inbound door (`inbound.scheme: module`), raw:
  // the module checks it and answers its events, a refusal, or the reply
  // the host sends as it is (a handshake). Paired with that declaration.
  checkInbound: {
    params: WireCheckInboundInput,
    result: WireInboundCheck,
  },
  // One run of a declared periodic task, for one install.
  runPeriodic: {
    params: z.object({ name: z.string().min(1) }),
    result: z.null(),
  },
  // One call of a declared plugin. `config` is the author's arguments, by
  // name; `extractedContext` the fields extracted so far when the plugin runs
  // inside a `through [ … ]` stage (empty otherwise). The answer is what the
  // plugin added: fetched `text` to extract from, `data` fields, `records`
  // (one per thing it fetched, for a records output), an `outcome` in its own
  // words for the trace, and `costMicrodollars`, what its own work cost that
  // nothing else priced.
  invokePlugin: {
    params: z.object({
      name: z.string().min(1),
      config: z.record(z.string(), z.unknown()),
      extractedContext: z.record(z.string(), z.unknown()),
    }),
    result: WirePluginResult,
  },
} as const;

export type MethodName = keyof typeof METHODS;
