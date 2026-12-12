// A component that draws random values with the web standard's calls, for the
// proof that each instance and each call of a WebAssembly module draws fresh
// ones (the kit's component test, and listen-fire's own through the built
// tool). Its answer is text: JSON of what it drew. Given a base URL, it sends
// the 10,000 ids and the 1 MB there instead and answers how much it sent, since
// a run's history keeps at most 64 KiB of what a program returns.

import '../../../component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import type { PluginDeclaration } from 'engine-contracts';

import { componentAdapter } from '../../../component_entry';
import { defineModule } from '../../../define';

const DRAW: PluginDeclaration = {
  priced: false,
  signature: {
    name: 'draw',
    description: 'Draws random values.',
    params: [{ name: 'mode', type: { kind: 'string' }, required: true, description: '`once`, `ids` or `bytes`.' }],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'string' }, description: 'JSON of what was drawn.' },
  },
};

const IDS = 10_000;
const CHUNK = 65_536;
const CHUNKS = 16;

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function base64(bytes: Uint8Array): string {
  let binary = '';
  // QuickJS takes at most 65,535 arguments in one call.
  for (let at = 0; at < bytes.length; at += 8192) binary += String.fromCharCode(...bytes.subarray(at, at + 8192));
  return btoa(binary);
}

function drawn(mode: unknown): unknown {
  switch (mode) {
    // 32 bytes, an id and a Math.random, twice: two draws in one call.
    case 'once':
      return [0, 1].map(() => ({ bytes: hex(crypto.getRandomValues(new Uint8Array(32))), id: crypto.randomUUID(), math: Math.random() }));
    case 'ids':
      return Array.from({ length: IDS }, () => crypto.randomUUID());
    // 1 MB, drawn 65,536 bytes (the most one call fills) at a time.
    case 'bytes': {
      const all = new Uint8Array(CHUNK * CHUNKS);
      for (let at = 0; at < all.length; at += CHUNK) crypto.getRandomValues(all.subarray(at, at + CHUNK));
      return base64(all);
    }
    default:
      throw new Error(`unknown mode ${String(mode)}`);
  }
}

export const dicerModule = defineModule({
  kind: 'plugin',
  name: '@acme/dicer',
  credentials: [],
  plugins: [DRAW],
  create: (ctx) => ({
    async invokePlugin({ config }) {
      const value = JSON.stringify(drawn(config.mode));
      const base = ctx.config.baseUrlOverride;
      if (base === undefined || config.mode === 'once') return { data: { value } };
      const answer = await ctx.fetch(`${base}/drawn/${String(config.mode)}`, { method: 'POST', body: value });
      if (!answer.ok) throw new Error(`the test's server answered ${answer.status}`);
      return { data: { value: `sent ${value.length} characters` } };
    },
  }),
});

export const adapter = componentAdapter(dicerModule, { log, baseUrlOverride });
