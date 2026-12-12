// A component that hashes, for the test of the kit's hashing inside a
// WebAssembly component (which has no `crypto`). Each call answers what the
// kit's functions make of what it was handed, for the test to compare with
// Node's.

import '../../../component/install';

import { log } from 'lf:module/host@0.1.0';
import type { PluginDeclaration } from 'engine-contracts';

import { componentAdapter } from '../../../component_entry';
import { defineModule } from '../../../define';
import { hmacSha256, sha256, toHex, utf8 } from '../../../hashing';
import { verifyStripeSignature } from '../../../stripe_signature';

const HASH: PluginDeclaration = {
  priced: false,
  signature: {
    name: 'hash',
    description: 'Hashes what it is handed.',
    params: [{ name: 'mode', type: { kind: 'string' }, required: true, description: '`text`, `stripe` or `big`.' }],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'string' }, description: 'Nothing; the answer is its data.' },
  },
};

function text(config: Readonly<Record<string, unknown>>, name: string): string {
  const value = config[name];
  if (typeof value !== 'string') throw new Error(`${name} is not text`);
  return value;
}

/** 1 MB that is not all one byte. */
const BIG = Uint8Array.from({ length: 1_000_000 }, (_, i) => i % 251);

export const hasherModule = defineModule({
  kind: 'plugin',
  name: '@lf/hasher',
  credentials: [],
  plugins: [HASH],
  create: () => ({
    async invokePlugin({ config }) {
      switch (text(config, 'mode')) {
        case 'text': {
          const key = utf8(text(config, 'key'));
          const message = utf8(text(config, 'message'));
          return { data: { sha256: toHex(sha256(message)), hmac: toHex(hmacSha256(key, message)) } };
        }
        case 'stripe': {
          const header = text(config, 'header');
          const request = { header: (name: string) => (name === 'stripe-signature' ? header : undefined), bytes: utf8(text(config, 'body')) };
          const verdict = verifyStripeSignature(request, { secret: text(config, 'secret'), nowSeconds: Number(text(config, 'now')) });
          return { data: { verdict: JSON.stringify(verdict) } };
        }
        case 'big':
          return { data: { hmac: toHex(hmacSha256(utf8(text(config, 'key')), BIG)) } };
        default:
          throw new Error(`unknown mode ${text(config, 'mode')}`);
      }
    },
  }),
});

export const adapter = componentAdapter(hasherModule, { log });
