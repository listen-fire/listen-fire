// A component that offers functions and keeps state and moves files: `count` adds one to a count kept in
// the call's state and answers it; `keep` stores a file through the call's files and answers its name.

import '../../../component/install';

import * as files from 'lf:module/call-files@0.1.0';
import { log } from 'lf:module/host@0.1.0';

import type { PluginDeclaration } from 'engine-contracts';

import { componentScopedAdapter } from '../../../component_entry';
import { defineFilesModule } from '../../../define';

const declared = (name: string, type: 'number' | 'string'): PluginDeclaration => ({
  priced: false,
  signature: { name, description: name, params: [], dataDependency: 'none', additions: {}, effects: {}, output: { kind: 'value', type: { kind: type } } },
});

async function* bytesOf(text: string) {
  yield new TextEncoder().encode(text);
}

export const plugkeeperModule = defineFilesModule({
  kind: 'plugin',
  name: '@acme/plugkeeper',
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  plugins: [declared('count', 'number'), declared('keep', 'string')],
  create: (ctx) => ({
    async invokePlugin({ name }) {
      if (name === 'count') {
        for (;;) {
          const seen = await ctx.kv.get('count');
          const count = typeof seen === 'number' ? seen + 1 : 1;
          if (await ctx.kv.compareAndSet('count', seen, count)) return { data: { value: count } };
        }
      }
      const file = await ctx.files.put(bytesOf('kept'), { name: 'kept.txt', contentType: 'text/plain' });
      return { data: { value: file.name ?? '' } };
    },
  }),
});

export const scopedAdapter = componentScopedAdapter(plugkeeperModule, { log, files });
