// Context parts an embedder fills a module's context with when it loads the
// module in its own process: the install's credential read from the
// embedder's secrets (one tenant's vault entry), and module state kept in
// memory. The platform builds the same parts over its own tables
// (lf-platform's apps/api builtin_modules.ts).

import type { WireCredentialDeclarationShape } from 'engine-contracts';
import { DEFAULT_REFRESH_WINDOW_MS, expiresWithin, type Refresher, type SecretFields, type SecretsFamily } from 'module-runtime/secrets/family';
import { holdsNoToken, jwtBearerRefresher, refuseTokenUpdate, sentFields, type JwtBearerCredential, type TokenSettings } from 'module-runtime/secrets/jwt_bearer';
import { declaredRefresher, type OAuth2ClientApp } from 'module-runtime/secrets/oauth2';

import type { CredentialFields, ModuleCredential, ModuleKv } from './define';
import { sameJsonValue } from './kv_compare';

/**
 * The credential stored at `ref` in `secrets`, as a module reads it: its
 * fields read per call, a provider's change written back through the family
 * (under the store's lock).
 *
 * With `oauth2` (the module's declaration of the credential and the
 * embedder's app at the provider), an `oauth2` credential is refreshed by the
 * declared token URL: before a call when it expires within the window, and
 * when the provider refuses its token (`refresh`). Through the family, so one
 * refresh runs at a time per credential and two callers never spend the same
 * refresh token. A `static` declaration refreshes nothing.
 *
 * With `jwtBearer`, the host makes the token from the key field before the
 * first call and again before it ends (`jwtBearerRefresher`). Whatever the
 * kind, the module is handed every field but a `jwtBearer` key and the
 * host's `lf_token_` fields (`sentFields`), and a value shaped like a private
 * key in any other field fails the read by name.
 */
export function secretsCredential(input: {
  name: string;
  ref: string;
  secrets: SecretsFamily;
  /** How a refusal names the module. Default: the credential's name. */
  module?: string;
  jwtBearer?: {
    declaration: JwtBearerCredential;
    /** The module the declaration is approved for, as its pin names it. */
    approvedFor: string;
    settings?: TokenSettings;
    fetch?: typeof fetch;
    /** `listen-fire/{version}`. */
    userAgent?: string;
  };
  oauth2?: {
    declaration: WireCredentialDeclarationShape;
    /** The embedder's app at the provider. Absent: the credential's own
     *  `client_id` and `client_secret` fields, if it holds them. */
    client?: OAuth2ClientApp;
    /** How long before expiry a token is refreshed. Default 30 seconds. */
    windowMs?: number;
    fetch?: typeof fetch;
  };
}): ModuleCredential {
  const { name, ref, secrets, oauth2, jwtBearer } = input;
  const module = input.module ?? name;
  const declarations = jwtBearer === undefined ? [] : [jwtBearer.declaration];
  const sent = (fields: SecretFields): CredentialFields => sentFields(module, declarations, fields);
  let refresher: Refresher | undefined;
  if (jwtBearer !== undefined) {
    refresher = jwtBearerRefresher({
      module: jwtBearer.approvedFor,
      declaration: jwtBearer.declaration,
      ...(jwtBearer.settings !== undefined ? { settings: jwtBearer.settings } : {}),
      ...(jwtBearer.fetch !== undefined ? { fetch: jwtBearer.fetch } : {}),
      ...(jwtBearer.userAgent !== undefined ? { userAgent: jwtBearer.userAgent } : {}),
    });
  } else if (oauth2 !== undefined) {
    refresher = declaredRefresher(oauth2.declaration, {
      ...(oauth2.client !== undefined ? { client: oauth2.client } : {}),
      ...(oauth2.fetch !== undefined ? { fetch: oauth2.fetch } : {}),
    });
  }
  const credential: ModuleCredential = {
    name,
    fields: async () => sent((await secrets.resolve(ref)).fields),
    update: async (fields) => {
      if (jwtBearer !== undefined) refuseTokenUpdate(module, jwtBearer.declaration, fields);
      await secrets.update(ref, fields);
    },
  };
  if (refresher === undefined) return credential;
  const windowMs = oauth2?.windowMs ?? DEFAULT_REFRESH_WINDOW_MS;
  // A jwtBearer credential holds no token until the host makes one, and one with no end is never stale by time.
  const stale = (fields: SecretFields) => (jwtBearer !== undefined && holdsNoToken(fields)) || expiresWithin(fields, windowMs);
  const refreshed = refresher;
  return {
    ...credential,
    fields: async () => {
      const record = await secrets.resolve(ref);
      if (!stale(record.fields)) return sent(record.fields);
      return sent((await secrets.refresh(ref, { seenVersion: record.version, refresher: refreshed })).fields);
    },
    // The provider refused a token before its expiry.
    refresh: async () => sent((await secrets.refresh(ref, { seenVersion: (await secrets.resolve(ref)).version, refresher: refreshed })).fields),
  };
}

/** Module state in memory: one process, gone when it exits. */
export function memoryKv(): ModuleKv {
  const entries = new Map<string, unknown>();
  return {
    get: async (key) => entries.get(key),
    set: async (key, value) => {
      entries.set(key, value);
    },
    delete: async (key) => {
      entries.delete(key);
    },
    list: async (prefix) => [...entries].filter(([key]) => key.startsWith(prefix)).map(([key, value]) => ({ key, value })),
    // No await between the read and the write: one process, so nothing interleaves.
    compareAndSet: async (key, expected, value) => {
      if (!sameJsonValue(entries.get(key), expected)) return false;
      entries.set(key, value);
      return true;
    },
  };
}
