// A component that offers one function taking a record with a member a call may leave out, for the
// test that the Node loader returns a plugin's declared inputs unchanged.

import '../../../component/install';

import { log } from 'lf:module/host@0.1.0';
import type { PluginDeclaration } from 'engine-contracts';

import { componentAdapter } from '../../../component_entry';
import { defineModule } from '../../../define';

export const CONVERT: PluginDeclaration = {
  priced: false,
  pure: true,
  maxAgeSeconds: 60,
  signature: {
    name: 'convert',
    description: 'Converts an amount.',
    params: [
      {
        name: 'input',
        type: { kind: 'record', fields: { amount: { kind: 'number' }, base: { kind: 'string' }, note: { kind: 'string' } }, optional: ['note'] },
        required: true,
        description: 'What to convert.',
      },
      { name: 'rounding', type: { kind: 'enum', values: ['up', 'down'] } },
    ],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'number' } },
  },
};

export const pluggerModule = defineModule({
  kind: 'plugin',
  name: '@acme/plugger',
  credentials: [],
  plugins: [CONVERT],
  create: () => ({
    async invokePlugin({ config }) {
      return { data: { value: JSON.stringify(config) } };
    },
  }),
});

export const adapter = componentAdapter(pluggerModule, { log });
