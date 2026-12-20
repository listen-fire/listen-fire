// A component that declares what its test asks for: the JSON its base URL
// override holds is laid over a manifest with no credentials and no settings,
// so one build can declare each credential and setting a test of the host's
// manifest read needs. With no override it declares a Google service account
// as a `jwtBearer` credential. Any other call answers the settings and the
// credential it was handed, as they arrived, so a test reads what the host
// sent it. A setting named `update` holds the JSON of the fields the call
// answers as an update to its credential; one named `echo` answers the credential it was sent as the
// update's `seen` field. Either answers an empty list.

import { baseUrlOverride } from 'lf:module/host@0.1.0';
import { takeHostPart } from '../../../../../packages/module-kit/component/call';
import { installComponentGlobals } from '../../../../../packages/module-kit/component/globals';

installComponentGlobals();

const MANIFEST = {
  protocolVersion: 2,
  adapterType: 'declarer',
  displayName: 'Declarer',
  supportedTriggers: [],
  methods: [],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
};

const GOOGLE_SERVICE_ACCOUNT = {
  credentials: [
    {
      name: 'gsa',
      kind: 'jwtBearer',
      fields: [{ name: 'client_email', secret: false }, { name: 'private_key' }],
      jwtBearer: {
        key: 'private_key',
        algorithm: 'RS256',
        claims: { iss: { field: 'client_email' }, scope: { text: 'https://www.googleapis.com/auth/cloud-platform' } },
        audience: 'tokenAddress',
        statementSeconds: 300,
        tokenAddress: [{ text: 'https://oauth2.googleapis.com/token' }],
        statementIn: 'assertionForm',
        answer: { token: 'access_token', expiresIn: 'expires_in' },
      },
    },
  ],
};

export const adapter = {
  async handle(_tenant: string, envelope: string): Promise<string> {
    const asked: { method?: string; settings?: unknown; credential?: unknown } = JSON.parse(envelope);
    const part = takeHostPart(asked);
    if (asked.method === 'manifest') {
      const declared = part !== undefined ? part.baseUrlOverride : baseUrlOverride();
      return JSON.stringify({ ok: true, result: { ...MANIFEST, ...(declared ? JSON.parse(declared) : GOOGLE_SERVICE_ACCOUNT) } });
    }
    const setting = (name: string): unknown => (asked.settings !== undefined && typeof asked.settings === 'object' ? Reflect.get(asked.settings, name) : undefined);
    const credential = asked.credential !== undefined && typeof asked.credential === 'object' ? asked.credential : undefined;
    const update = setting('update');
    const echo = setting('echo');
    if (credential !== undefined && (typeof update === 'string' || typeof echo === 'string')) {
      const fields = typeof update === 'string' ? JSON.parse(update) : { seen: JSON.stringify(credential) };
      return JSON.stringify({ ok: true, result: [], credentialUpdate: { name: Reflect.get(credential, 'name'), fields } });
    }
    return JSON.stringify({ ok: true, result: { settings: asked.settings ?? null, credential: asked.credential ?? null } });
  },
};
