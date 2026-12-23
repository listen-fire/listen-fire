// A component whose manifest names its plugins as written by hand (spec.ts), as a module not built with
// the TypeScript kit would: the answer to `manifest` is the real one with its `plugins` replaced.

import '../../../component/install';

import { log } from 'lf:module/host@0.1.0';

import type { PluginDeclaration } from 'engine-contracts';

import { componentAdapter } from '../../../component_entry';
import { defineModule } from '../../../define';
import { HAND_PLUGINS } from './spec';

// Declared only so the kit builds a manifest: the answer to the manifest call is replaced below.
const PLACEHOLDER: PluginDeclaration = {
  priced: false,
  signature: { name: 'placeholder', description: 'placeholder', params: [], dataDependency: 'none', additions: {}, effects: {}, output: { kind: 'value', type: { kind: 'string' } } },
};

const inner = componentAdapter(
  defineModule({ kind: 'plugin', name: '@acme/handspec', credentials: [], plugins: [PLACEHOLDER], create: () => ({ async invokePlugin() { return { data: { value: 'x' } }; } }) }),
  { log },
);

export const adapter = {
  async handle(tenant: string, envelope: string): Promise<string> {
    const answer = await inner.handle(tenant, envelope);
    const request: unknown = JSON.parse(envelope);
    if (typeof request !== 'object' || request === null || Reflect.get(request, 'method') !== 'manifest') return answer;
    const body: unknown = JSON.parse(answer);
    if (typeof body !== 'object' || body === null) return answer;
    const result: unknown = Reflect.get(body, 'result');
    if (typeof result !== 'object' || result === null) return answer;
    return JSON.stringify({ ...body, result: { ...result, plugins: HAND_PLUGINS } });
  },
};
