// The module additions to protocol version 2 (credentials, declared inbound
// signatures, poll and periodic tasks) are a minor: a message an older client
// or server sends still validates, and a new one round-trips through the
// schemas unchanged.
import {
  INBOUND_SIGNATURE_SCHEMES,
  METHODS,
  PROTOCOL_VERSION,
  RpcRequest,
  HostLimitRequest,
  RpcResponse,
  WireManifestResult,
  WireModuleSetting,
  RETIRED_MANIFEST_KEYS,
  retiredEntryKey,
} from '../index';

const OLD_MANIFEST = {
  protocolVersion: 2,
  adapterType: 'acme_crm',
  supportedTriggers: ['webhook'],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord', 'updateRecord', 'deleteRecord'],
};

const MODULE_MANIFEST = {
  ...OLD_MANIFEST,
  adapterType: 'attio',
  methods: [...OLD_MANIFEST.methods, 'poll', 'refreshCredential', 'runPeriodic', 'preprocessInbound'],
  credentials: [
    {
      name: 'attio',
      kind: 'oauth2',
      fields: [{ name: 'workspace_id', label: 'Workspace', secret: false }],
      oauth2: {
        authorizeUrl: 'https://app.attio.com/authorize',
        tokenUrl: 'https://app.attio.com/oauth/token',
        scopes: ['record_permission:read-write'],
        clientAuth: 'body',
        pkce: true,
        authorizeParams: { access_type: 'offline' },
      },
    },
    { name: 'attio_key', kind: 'static', fields: [{ name: 'api_key' }, { name: 'region', optional: true, secret: false }] },
  ],
  inbound: {
    providerKey: 'attio',
    scheme: 'attio',
    signatureHeaders: ['attio-signature', 'x-attio-signature'],
    intercepts: ['slack_url_verification'],
  },
  poll: { intervalSeconds: 300 },
  periodic: [{ name: 'renew_webhook', intervalSeconds: 86_400 }],
};

describe('a version-2 message from before the module additions', () => {
  it('validates: a manifest that declares nothing new', () => {
    expect(WireManifestResult.parse(OLD_MANIFEST)).toEqual(OLD_MANIFEST);
  });

  it('validates: a request with no credential, and both response arms with no update', () => {
    const request = { protocolVersion: PROTOCOL_VERSION, method: 'describe', cacheScopeId: 'c0ffee', params: { typeId: 'Company' } };
    expect(RpcRequest.parse(request)).toEqual(request);
    expect(RpcResponse.parse({ ok: true, result: null })).toEqual({ ok: true, result: null });
    const failure = { ok: false, error: { code: 'adapter_error', message: 'CRM timed out', retryable: true } };
    expect(RpcResponse.parse(failure)).toEqual(failure);
  });

  it('reads the requests an answer states as a whole number, and drops anything else as absent', () => {
    expect(RpcResponse.parse({ ok: true, requests: 3 })).toEqual({ ok: true, requests: 3 });
    expect(RpcResponse.parse({ ok: true, requests: 0 })).toEqual({ ok: true, requests: 0 });
    for (const unread of [-1, 1.5, '3', null, {}]) {
      expect(RpcResponse.parse({ ok: true, requests: unread })).toEqual({ ok: true });
    }
  });

  it('validates: an error with a refusal member, and keeps it', () => {
    const refused = { ok: false, error: { code: 'write_not_applied', message: 'held', retryable: false, refusal: { kind: 'LegalHold', fields: { caseId: 'C-7' } } } };
    expect(RpcResponse.parse(refused)).toEqual(refused);
  });
});

describe('a module manifest', () => {
  it('round-trips every declaration', () => {
    const parsed = WireManifestResult.parse(MODULE_MANIFEST);
    expect(parsed).toEqual(MODULE_MANIFEST);
    expect(WireManifestResult.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(MODULE_MANIFEST);
  });

  it('refuses each key 0.13 retired, by name, as listen-fire describe does', () => {
    for (const key of RETIRED_MANIFEST_KEYS) {
      const result = WireManifestResult.safeParse({ ...OLD_MANIFEST, [key]: [] });
      expect(result.success).toBe(false);
      expect(result.error?.issues.map((issue) => issue.message)).toContain(retiredEntryKey(OLD_MANIFEST.adapterType, { [key]: [] }, RETIRED_MANIFEST_KEYS));
    }
  });

  it('keeps a declared live schema', () => {
    const manifest = { ...OLD_MANIFEST, introspectedSchema: true };
    expect(WireManifestResult.parse(manifest)).toEqual(manifest);
  });

  it('accepts each declared signature scheme', () => {
    for (const scheme of INBOUND_SIGNATURE_SCHEMES) {
      const manifest = { ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, scheme } };
      expect(WireManifestResult.safeParse(manifest).success).toBe(true);
    }
    expect([...INBOUND_SIGNATURE_SCHEMES]).toEqual([
      'hmac_sha256_hex',
      'airtable_mac',
      'attio',
      'affinity_hex_or_b64',
      'slack_v0',
      'telegram_secret_token',
      'remote',
    ]);
  });

  const refusal = (manifest: unknown) => {
    const result = WireManifestResult.safeParse(manifest);
    if (result.success) throw new Error('expected the manifest to be refused');
    return result.error.issues.map((issue) => `${issue.path.join('.')}: ${issue.message}`);
  };

  it('refuses a scheme or an intercept the host does not know, rather than not verifying', () => {
    expect(refusal({ ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, scheme: 'md5' } })[0]).toMatch(/^inbound\.scheme/);
    expect(refusal({ ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, intercepts: ['ping'] } })[0]).toMatch(/^inbound\.intercepts/);
  });

  it('refuses a resendWindowSeconds that is not a positive whole number, in the words listen-fire uses', () => {
    expect(WireManifestResult.parse({ ...MODULE_MANIFEST, resendWindowSeconds: 259_200 }).resendWindowSeconds).toBe(259_200);
    for (const resendWindowSeconds of [0, -1, 1.5, '3600']) {
      expect(refusal({ ...MODULE_MANIFEST, resendWindowSeconds })).toEqual(['resendWindowSeconds: expected a positive whole number']);
    }
  });

  it('takes a module that checks its own inbound only with checkInbound, and no headers', () => {
    const checked = { ...MODULE_MANIFEST, inbound: { providerKey: 'mail', scheme: 'module' } };
    expect(WireManifestResult.safeParse({ ...checked, methods: [...MODULE_MANIFEST.methods, 'checkInbound'] }).success).toBe(true);
    expect(refusal(checked)).toEqual(['methods: declares `inbound` but does not list `checkInbound` in methods']);
    expect(refusal({ ...MODULE_MANIFEST, methods: [...MODULE_MANIFEST.methods, 'checkInbound'] })).toEqual([
      'inbound: lists `checkInbound` in methods but declares no `inbound`',
    ]);
  });

  it('refuses a signature header that is not a lower-case header name, and an empty list', () => {
    expect(refusal({ ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, signatureHeaders: ['Attio-Signature'] } })[0]).toMatch(
      /lower-case header name/,
    );
    expect(refusal({ ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, signatureHeaders: [] } })[0]).toMatch(/^inbound\.signatureHeaders/);
  });

  it('takes the headers a kept request holds, and refuses one that may carry a credential', () => {
    const checked = { ...MODULE_MANIFEST, methods: [...MODULE_MANIFEST.methods, 'checkInbound'] };
    const keeping = { ...checked, inbound: { providerKey: 'mail', scheme: 'module', captureHeaders: ['content-type', 'svix-id'] } };
    expect(WireManifestResult.parse(keeping)).toEqual(keeping);
    for (const header of ['authorization', 'cookie', 'stripe-signature', 'svix-signature', 'x-hub-signature-256', 'x-telegram-bot-api-secret-token', 'x-airtable-content-mac', 'x-goog-channel-token', 'x-gitlab-token', 'x-api-key', 'x-auth-token', 'x-hmac-sha256', 'x-password']) {
      expect(refusal({ ...checked, inbound: { providerKey: 'mail', scheme: 'module', captureHeaders: [header] } })).toEqual([
        'inbound.captureHeaders.0: a header that may carry a credential (a signature, a secret, a token, a key, authorization, an HMAC, a password or a cookie) is never kept',
      ]);
    }
    const signed = { ...MODULE_MANIFEST.inbound, signatureHeaders: ['x-check'] };
    expect(WireManifestResult.parse({ ...MODULE_MANIFEST, inbound: { ...signed, captureHeaders: ['x-thing'] } }).inbound).toEqual({ ...signed, captureHeaders: ['x-thing'] });
    expect(refusal({ ...MODULE_MANIFEST, inbound: { ...signed, captureHeaders: ['x-check'] } })).toEqual(['inbound.captureHeaders: a header to keep is never one of its signature headers']);
  });

  it('takes the body and query fields dropped before a request is kept, each a non-empty name', () => {
    const redacting = { ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, redactFields: ['token'] } };
    expect(WireManifestResult.parse(redacting)).toEqual(redacting);
    expect(refusal({ ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, redactFields: [''] } })).toEqual(['inbound.redactFields.0: a field to drop is a non-empty name']);
  });

  it('takes the header a delivery id is read from, a lower-case header name', () => {
    const declared = { ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, deliveryId: { header: 'x-attio-delivery' } } };
    expect(WireManifestResult.parse(declared)).toEqual(declared);
    expect(refusal({ ...MODULE_MANIFEST, inbound: { ...MODULE_MANIFEST.inbound, deliveryId: { header: 'X-Bad' } } })).toEqual([
      'inbound.deliveryId.header: a delivery id header is a lower-case header name',
    ]);
  });

  it('refuses an OAuth 2 credential without its OAuth 2 declaration', () => {
    const { oauth2: _omitted, ...bare } = MODULE_MANIFEST.credentials[0];
    expect(refusal({ ...MODULE_MANIFEST, credentials: [bare] })[0]).toMatch(/^credentials\.0\.oauth2/);
  });

  it('refuses a declaration without its method, and a method without its declaration', () => {
    const without = (method: string) => MODULE_MANIFEST.methods.filter((name) => name !== method);
    expect(refusal({ ...MODULE_MANIFEST, methods: without('poll') })).toEqual(['methods: declares `poll` but does not list `poll` in methods']);
    expect(refusal({ ...MODULE_MANIFEST, methods: without('runPeriodic') })).toEqual([
      'methods: declares `periodic` but does not list `runPeriodic` in methods',
    ]);
    expect(refusal({ ...OLD_MANIFEST, methods: [...OLD_MANIFEST.methods, 'poll'] })).toEqual([
      'poll: lists `poll` in methods but declares no `poll`',
    ]);
    expect(refusal({ ...OLD_MANIFEST, methods: [...OLD_MANIFEST.methods, 'refreshCredential'] })).toEqual([
      'credentials: lists `refreshCredential` in methods but declares no `credentials`',
    ]);
  });

  it('declares a credential without `refreshCredential`: the host refreshes OAuth 2 itself', () => {
    const methods = MODULE_MANIFEST.methods.filter((name) => name !== 'refreshCredential');
    expect(WireManifestResult.safeParse({ ...MODULE_MANIFEST, methods }).success).toBe(true);
  });

  it('refuses a credential or a periodic task declared twice', () => {
    const twice = { ...MODULE_MANIFEST, credentials: [MODULE_MANIFEST.credentials[1], MODULE_MANIFEST.credentials[1]] };
    expect(refusal(twice)).toEqual(['credentials: `attio_key` is declared twice']);
    const periodic = [...MODULE_MANIFEST.periodic, ...MODULE_MANIFEST.periodic];
    expect(refusal({ ...MODULE_MANIFEST, periodic })).toEqual(['periodic: `renew_webhook` is declared twice']);
  });
});

describe('a jwtBearer credential', () => {
  const GOOGLE = {
    name: 'google_service_account',
    kind: 'jwtBearer',
    fields: [{ name: 'client_email', secret: false }, { name: 'private_key' }, { name: 'subject', secret: false, optional: true }],
    jwtBearer: {
      key: 'private_key',
      algorithm: 'RS256',
      claims: { iss: { field: 'client_email' }, scope: { text: 'https://www.googleapis.com/auth/cloud-platform' }, sub: { field: 'subject', optional: true } },
      audience: 'tokenAddress',
      statementSeconds: 300,
      tokenAddress: [{ text: 'https://oauth2.googleapis.com/token' }],
      statementIn: 'assertionForm',
      answer: { token: 'access_token', expiresIn: 'expires_in' },
    },
  };
  const manifest = (jwtBearer: Record<string, unknown>) => ({ ...OLD_MANIFEST, credentials: [{ ...GOOGLE, jwtBearer: { ...GOOGLE.jwtBearer, ...jwtBearer } }] });
  const refusal = (jwtBearer: Record<string, unknown>) => {
    const result = WireManifestResult.safeParse(manifest(jwtBearer));
    if (result.success) throw new Error('expected the manifest to be refused');
    return result.error.issues.map((issue) => issue.path.join('.'));
  };

  it('round-trips the declaration, held to its schema', () => {
    const read = WireManifestResult.parse(manifest({ exchangeHeaders: { accept: 'application/json' } }));
    expect(read.credentials?.[0]).toEqual({ ...GOOGLE, jwtBearer: { ...GOOGLE.jwtBearer, exchangeHeaders: { accept: 'application/json' } } });
    expect(refusal({ algorithm: 'HS256' })).toEqual(['credentials.0.jwtBearer.algorithm']);
    expect(refusal({ audience: 'anyone' })).toEqual(['credentials.0.jwtBearer.audience']);
    expect(refusal({ statementIn: 'query' })).toEqual(['credentials.0.jwtBearer.statementIn']);
    for (const seconds of [0, 3601, 1.5]) expect(refusal({ statementSeconds: seconds })).toEqual(['credentials.0.jwtBearer.statementSeconds']);
    expect(refusal({ tokenAddress: [] })).toEqual(['credentials.0.jwtBearer.tokenAddress']);
    expect(refusal({ tokenAddress: [{ text: 'https://a.test/', field: 'subject' }] })).toEqual(['credentials.0.jwtBearer.tokenAddress.0']);
    expect(refusal({ claims: { iss: { text: 'x', optional: true } } })).toEqual(['credentials.0.jwtBearer.claims.iss']);
    expect(refusal({ answer: { token: 'access_token', expiresIn: 'a', expiresAt: 'b' } })).toEqual(['credentials.0.jwtBearer.answer']);
    expect(WireManifestResult.safeParse({ ...OLD_MANIFEST, credentials: [{ ...GOOGLE, jwtBearer: undefined }] }).success).toBe(false);
  });
});

describe('the credential on the envelope', () => {
  const credential = { name: 'attio', fields: { access_token: 'at-1', refresh_token: 'rt-1', expires_at: '2026-10-17T12:00:00.000Z' } };
  const update = { name: 'attio', fields: { access_token: 'at-2', refresh_token: 'rt-2' } };

  it('round-trips a request carrying the resolved credential', () => {
    const request = { protocolVersion: PROTOCOL_VERSION, method: 'poll', cacheScopeId: 's', params: { config: {} }, credential };
    expect(RpcRequest.parse(JSON.parse(JSON.stringify(request)))).toEqual(request);
  });

  it('round-trips an update on a success and on a failure, so a rotated token is never lost', () => {
    const success = { ok: true, result: { events: [] }, credentialUpdate: update };
    expect(RpcResponse.parse(success)).toEqual(success);
    const failure = { ok: false, error: { code: 'adapter_error', message: 'refused', retryable: false }, credentialUpdate: update };
    expect(RpcResponse.parse(failure)).toEqual(failure);
  });

  it('refuses a field that is not a string', () => {
    expect(RpcRequest.safeParse({ protocolVersion: '2', method: 'poll', cacheScopeId: 's', params: {}, credential: { name: 'a', fields: { expires_in: 3600 } } }).success).toBe(
      false,
    );
  });
});

describe('the module methods', () => {
  it('poll: an edge and its cursor in, its arrivals and the next cursor out; the 0.12 settings poll is refused', () => {
    const params = { edge: 'Notes', cursor: { since: '2026-10-17' } };
    expect(METHODS.poll.params.parse(params)).toEqual(params);
    expect(METHODS.poll.params.safeParse({ config: { every: 600 }, checkpoint: { since: '2026-10-17' } }).success).toBe(false);
    const result = { arrivals: [{ edge: 'Notes', identity: 'n-1', landing: { recordId: 'n-1', fields: { Title: 'a' } } }], cursor: { since: '2026-10-18' } };
    expect(METHODS.poll.result.parse(result)).toEqual(result);
    expect(METHODS.poll.result.safeParse({ events: [], checkpoint: {} }).success).toBe(false);
  });

  it('event subscriptions: one edge\'s arrivals (2.6); a 0.12 settings listen\'s webhook is only removed or refreshed', () => {
    const events = { events: ['note.created'], callbackUrl: 'https://lf.example/hook', current: { externalId: 'wh-1', events: [] }, scope: { shelf: 'red' } };
    expect(METHODS.ensureEventSubscription.params.safeParse(events).success).toBe(false);
    const filter = { type: 'compare', op: 'eq', left: { type: 'property', propertyTypeId: 'Title', fieldOnly: true }, right: { type: 'static', value: 'a' } };
    const edge = { edge: 'Notes', filter, scope: 'board-1', callbackUrl: 'https://lf.example/hook/edge-1', current: { externalId: 'wh-2' } };
    expect(METHODS.ensureEventSubscription.params.parse(edge)).toEqual(edge);
    expect(METHODS.ensureEventSubscription.params.safeParse({ callbackUrl: 'https://lf.example/hook' }).success).toBe(false);
    expect(METHODS.ensureEventSubscription.params.safeParse({ edge: '', callbackUrl: 'https://lf.example/hook' }).success).toBe(false);
    const removed = { edge: 'Notes', scope: 'board-1', callbackUrl: 'https://lf.example/hook/edge-1', externalId: 'wh-2' };
    expect(METHODS.removeEventSubscription.params.parse(removed)).toEqual(removed);
    expect(METHODS.removeEventSubscription.params.parse({ callbackUrl: 'u', scope: { shelf: 'red' } })).toEqual({ callbackUrl: 'u', scope: { shelf: 'red' } });
    expect(METHODS.refreshEventSubscription.params.parse({ edge: 'Notes', filter, externalId: 'wh-2' })).toEqual({ edge: 'Notes', filter, externalId: 'wh-2' });
    expect(METHODS.refreshEventSubscription.params.parse({ externalId: 'wh-1', scope: { shelf: 'red' } })).toEqual({ externalId: 'wh-1', scope: { shelf: 'red' } });
  });

  it('refreshCredential: the changed fields out', () => {
    expect(METHODS.refreshCredential.params.parse({})).toEqual({});
    expect(METHODS.refreshCredential.result.parse({ fields: { access_token: 'at-2' } })).toEqual({ fields: { access_token: 'at-2' } });
  });

  it('checkInbound: an accepted request may name the delivery id, never an empty one', () => {
    const accepted = { outcome: 'accepted', events: [], deliveryId: 'd-1' };
    expect(METHODS.checkInbound.result.parse(accepted)).toEqual(accepted);
    expect(METHODS.checkInbound.result.safeParse({ ...accepted, deliveryId: '' }).success).toBe(false);
  });

  it('runPeriodic: a declared task by name, answered with null', () => {
    expect(METHODS.runPeriodic.params.parse({ name: 'renew_webhook' })).toEqual({ name: 'renew_webhook' });
    expect(METHODS.runPeriodic.result.parse(null)).toBeNull();
  });
});

// A plugin module: its plugins declared as one package, called by
// `invokePlugin` (ev3-kit; within version 2, no bump).
const PLUGIN_MANIFEST = {
  ...OLD_MANIFEST,
  adapterType: 'web',
  supportedTriggers: [],
  methods: ['manifest', 'invokePlugin'],
  plugins: {
    package: '@lf/web',
    plugins: [
      {
        name: 'fetch-url',
        spec: {
          args: ['url', 'email'],
          priced: false,
          argTypes: { url: 'text', email: 'text' },
          requiredArgs: ['url'],
          effects: { reads: ['the web'] },
          output: { kind: 'value', type: 'text' },
        },
      },
    ],
  },
};

describe('a plugin module', () => {
  it('round-trips its package of plugins', () => {
    expect(WireManifestResult.parse(PLUGIN_MANIFEST)).toEqual(PLUGIN_MANIFEST);
  });

  it('refuses plugins without `invokePlugin`, `invokePlugin` without plugins, and a plugin declared twice', () => {
    expect(WireManifestResult.safeParse({ ...PLUGIN_MANIFEST, methods: ['manifest'] }).success).toBe(false);
    const { plugins: _plugins, ...bare } = PLUGIN_MANIFEST;
    expect(WireManifestResult.safeParse(bare).success).toBe(false);
    const twice = { ...PLUGIN_MANIFEST.plugins, plugins: [...PLUGIN_MANIFEST.plugins.plugins, { ...PLUGIN_MANIFEST.plugins.plugins[0], name: 'fetch_url' }] };
    expect(WireManifestResult.safeParse({ ...PLUGIN_MANIFEST, plugins: twice }).success).toBe(false);
  });

  it('refuses an empty package and a plugin name a program could not spell', () => {
    expect(WireManifestResult.safeParse({ ...PLUGIN_MANIFEST, plugins: { package: '@lf/web', plugins: [] } }).success).toBe(false);
    const badName = { package: '@lf/web', plugins: [{ ...PLUGIN_MANIFEST.plugins.plugins[0], name: 'Fetch URL' }] };
    expect(WireManifestResult.safeParse({ ...PLUGIN_MANIFEST, plugins: badName }).success).toBe(false);
  });

  it('invokePlugin: a plugin by name with its arguments in, what it added out', () => {
    const params = { name: 'fetch-url', config: { url: 'https://acme.test' }, extractedContext: {} };
    expect(METHODS.invokePlugin.params.parse(params)).toEqual(params);
    const result = { text: 'page', data: { title: 'Acme' }, records: [{ url: 'https://acme.test' }], outcome: 'fetched 1', costMicrodollars: 1200 };
    expect(METHODS.invokePlugin.result.parse(result)).toEqual(result);
    expect(METHODS.invokePlugin.result.parse({})).toEqual({});
    expect(METHODS.invokePlugin.result.safeParse({ costMicrodollars: -1 }).success).toBe(false);
  });
});

describe('a setting that gives an address', () => {
  it('validates with the port a URL that names none connects to, and without one', () => {
    const url = { name: 'url', secret: true, address: { defaultPort: 5432 } };
    expect(WireModuleSetting.parse(url)).toEqual(url);
    expect(WireModuleSetting.parse({ name: 'schema', optional: true })).toEqual({ name: 'schema', optional: true });
  });

  it('is refused with a port that is not one', () => {
    for (const defaultPort of [0, 65536, 5432.5]) {
      expect(WireModuleSetting.safeParse({ name: 'url', address: { defaultPort } }).success).toBe(false);
    }
    expect(WireModuleSetting.safeParse({ name: 'url', address: {} }).success).toBe(false);
  });
});

describe('the limits door\'s throttle request', () => {
  it('admits a fraction of a millisecond count, which the door reads as every named wait is read', () => {
    const throttle = { op: 'throttle', retryAfterMs: 1.5 };
    expect(HostLimitRequest.parse(throttle)).toEqual(throttle);
  });

  it('refuses a throttle that names no wait, absent or null, as the door answers it a bad request', () => {
    expect(HostLimitRequest.safeParse({ op: 'throttle' }).success).toBe(false);
    expect(HostLimitRequest.safeParse({ op: 'throttle', retryAfterMs: null }).success).toBe(false);
    expect(HostLimitRequest.safeParse({ op: 'throttle', retryAfterMs: 'soon' }).success).toBe(true);
  });
});
