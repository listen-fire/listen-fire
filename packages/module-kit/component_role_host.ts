// A component that fills a host role (models, judge, files or OCR), loaded in this process as the
// client of its slot: each `call` sends the module the slot protocol's envelope
// (docs/contracts/role-modules.md, "The envelope") and answers its result, or throws the module's
// refusal as `SlotClient` does. The component is loaded as an adapter's is (one instance, transpiled
// once per digest, the same lent imports), and each call is handed its host part in the envelope as
// an adapter's is, so a request the module sends through its call's `ctx.fetch` goes out as that
// call's. What differs is its export, `lf:module/<role>@0.1.0`, whose `handle` takes the envelope
// and no tenant, that it is lent no handle and no files, that only a judge is lent the models role, and
// that a call's time limit is the role's.

import { PROTOCOL_VERSION, isPlainObject } from 'engine-contracts';
import { SlotAnswerEnvelope, WireSlotManifest, type WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefused } from 'module-runtime/module_wire/wire';

import { OLDER_KIT_CODE, OlderKitRefusal } from './component_imports';
import { loadRoleInstance, loadingContext, type NodeRole } from './component_host';
import type { ModuleLog } from './define';
import type { AnsweringHost } from './host_models';

export type { NodeRole };

/**
 * How long a call of each role may take before it is let go, as listen-fire's role contracts set them
 * (`crates/lf/src/role_contract.rs`): a model call streams for minutes, a judge's asks one model call
 * and waits past it, a read of a scan may take as long as a model call, a file crosses in one call.
 * `RoleLoading.callDeadlineMs` overrides it.
 */
export const ROLE_CALL_DEADLINE_MS: Readonly<Record<NodeRole, number>> = { models: 600_000, judge: 610_000, ocr: 600_000, files: 120_000 };

export interface RoleLoading {
  role: NodeRole;
  /** How errors and logs name the module: the install's name. */
  name: string;
  /** How messages name the component: where the bytes came from. */
  shown: string;
  /** The hosts the module's package declares (`lf.reaches`). */
  reaches?: readonly string[];
  reachesAnyHost?: boolean;
  /** What the module's package says (`lf.name`, `lf.capabilities`). A judge may declare `models` and is then lent `models`; any other capability, and `models` declared by another role, is refused by name. */
  declared?: { package: string; capabilities: readonly string[] };
  /** The models a judge that declares `models` asks (`lf:module/host-models`): each ask answered with no cost, since
   *  the host charges it to the run whose judgment asked, as listen-fire does. The embed package's `modelsOverRole(...).asked`
   *  is one. Absent: such a judge is refused as it loads. */
  models?: AnsweringHost;
  /** The settings sent on every call: the embedder's, as listen-fire reads them from its install. */
  settings: Readonly<Record<string, string>>;
  /** The embedder's own address for the vendor, handed to every call in its envelope. */
  baseUrlOverride?: string;
  /** What the module's requests go through. Default: the global fetch. */
  fetch?: typeof fetch;
  /** Default: the role's own, `ROLE_CALL_DEADLINE_MS`. */
  callDeadlineMs?: number;
  log?: ModuleLog;
}

export interface RoleComponent {
  readonly role: NodeRole;
  /** declared.package, when given. */
  readonly package: string | undefined;
  readonly manifest: WireSlotManifestShape;
  /** One envelope as text, answered as the module answers it (the text of `{ ok, result }` or `{ ok: false, error }`): what a served slot module's HTTP body is. */
  handle(envelope: string): Promise<string>;
  /** `method` with `params`, the envelope built here with the loading's settings. Answers `result`, or throws `SlotRefused` with the module's code. */
  call(method: string, params: Record<string, unknown>): Promise<unknown>;
}

const NOT_AN_ENVELOPE = JSON.stringify({ ok: false, error: { code: 'bad_request', message: "the request is not the slot protocol's envelope", retryable: false } });

/**
 * The role component made from its `bytes`, which the caller checked (against a lock entry): the bytes
 * that were checked are the bytes that run. Loaded once per SHA-256 of the bytes, name, role and
 * allowed hosts. It is refused by name when the bytes export another role's interface.
 */
export async function loadRoleBytes(bytes: Uint8Array, options: RoleLoading): Promise<RoleComponent> {
  const { role, name, settings, baseUrlOverride, fetch: lentFetch, log } = options;
  const component = await loadRoleInstance(bytes, {
    role,
    name,
    shown: options.shown,
    callDeadlineMs: options.callDeadlineMs ?? ROLE_CALL_DEADLINE_MS[role],
    ...(options.reaches !== undefined ? { reaches: options.reaches } : {}),
    ...(options.reachesAnyHost !== undefined ? { reachesAnyHost: options.reachesAnyHost } : {}),
    ...(options.declared !== undefined ? { declared: options.declared } : {}),
    ...(options.models !== undefined ? { judgeModels: options.models } : {}),
    ...(log !== undefined ? { log } : {}),
  });
  const handle = async (text: string): Promise<string> => {
    let envelope: unknown;
    try {
      envelope = JSON.parse(text);
    } catch {
      return NOT_AN_ENVELOPE;
    }
    if (!isPlainObject(envelope)) return NOT_AN_ENVELOPE;
    const method = typeof envelope['method'] === 'string' ? envelope['method'] : 'handle';
    // Each call its own context: the loader hands the module the call's id and base URL in the envelope.
    const ctx = loadingContext({
      ...(lentFetch !== undefined ? { fetch: lentFetch } : {}),
      ...(baseUrlOverride !== undefined ? { baseUrlOverride } : {}),
      ...(log !== undefined ? { log } : {}),
    });
    try {
      return await component.call(ctx, { envelope, method });
    } catch (error) {
      // Answered as the slot protocol answers a refusal, so a caller of `call` gets it as `SlotRefused` with this code.
      if (error instanceof OlderKitRefusal) return JSON.stringify({ ok: false, error: { code: OLDER_KIT_CODE, message: error.message, retryable: false } });
      throw error;
    }
  };
  const call = async (method: string, params: Record<string, unknown>): Promise<unknown> => {
    const answered = await handle(JSON.stringify({ protocolVersion: PROTOCOL_VERSION, method, cacheScopeId: '<slot>', params, settings }));
    let json: unknown;
    try {
      json = JSON.parse(answered);
    } catch {
      throw new Error(`module "${name}" answered "${method}" with text that is not JSON`);
    }
    const envelope = SlotAnswerEnvelope.safeParse(json);
    if (!envelope.success) throw new Error(`module "${name}" answered "${method}" outside the slot protocol's envelope`);
    if (!envelope.data.ok) throw new SlotRefused(method, envelope.data.error.code, envelope.data.error.message, envelope.data.error.data);
    return envelope.data.result ?? null;
  };
  const manifest = WireSlotManifest.safeParse(await call('manifest', {}));
  if (!manifest.success) {
    const issue = manifest.error.issues[0];
    throw new Error(`module "${name}" answered "manifest" outside the slot protocol's shape: ${issue ? `${issue.path.join('.') || '(result)'}: ${issue.message}` : 'invalid'}`);
  }
  // The export named the role, so a manifest of another slot is the module's own mistake.
  if (manifest.data.slot !== role) throw new Error(`module "${name}" fills the ${role} role, but its manifest names the slot ${manifest.data.slot}`);
  return { role, package: options.declared?.package, manifest: manifest.data, handle, call };
}
