// A component that checks its own inbound requests (`scheme: 'module'`), for
// the test of the kit's reader of a request inside a WebAssembly component,
// which has no `Buffer` and no `crypto`. It reads the request with
// `inboundRequest`, checks a Stripe signature with the subscription's key, and
// answers what it read, for the test to compare with what was sent.

import '../../../component/install';

import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import { log } from 'lf:module/host@0.1.0';

import { componentAdapter } from '../../../component_entry';
import { defineModule } from '../../../define';
import { inboundRequest, refused, reply } from '../../../inbound';
import { verifyStripeSignature } from '../../../stripe_signature';

function readOnly(write: unknown): never {
  throw new Error(`inbounder writes nothing: ${JSON.stringify(write)}`);
}

export const inbounderModule = defineModule({
  kind: 'adapter',
  name: '@lf/inbounder',
  manifest: { adapterType: 'inbounder', displayName: 'Inbounder', supportedTriggers: [], methods: [] },
  credentials: [],
  inbound: { providerKey: 'inbounder', scheme: 'module', secretIssuedBy: 'provider' },
  create: () => ({
    adapterType: 'inbounder',
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [],
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => '',
    getRelated: async () => [],
    resolveFileRef: async () => {
      throw new Error('inbounder holds no bytes');
    },
    createRecord: readOnly,
    updateRecord: readOnly,
    deleteRecord: readOnly,
    async checkInbound(input) {
      const request = inboundRequest(input);
      if (request.secret === undefined) return refused(401);
      const verdict = verifyStripeSignature(request, { secret: request.secret, nowSeconds: Math.floor(Date.now() / 1000) });
      if (!verdict.ok) return refused(401);
      return reply(202, { json: { method: request.method, length: request.bytes.length, text: request.text(), body: request.json() ?? null, form: request.form(), query: request.query } });
    },
  }),
});

export const adapter = componentAdapter(inbounderModule, { log });
