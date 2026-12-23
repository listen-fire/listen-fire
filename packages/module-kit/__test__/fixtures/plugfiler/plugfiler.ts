// A component that offers a function and moves files, with no credential, so a host that runs only
// plugin modules that declare none runs it: `copy` reads the file it is handed through the call's
// files and stores a copy of its bytes, and answers the stored file's name.

import '../../../component/install';

import * as files from 'lf:module/call-files@0.1.0';
import { log } from 'lf:module/host@0.1.0';

import { isPlainObject, type FileRef } from 'engine-contracts';

import { componentScopedAdapter } from '../../../component_entry';
import { defineFilesModule } from '../../../define';

const isFile = (value: unknown): value is FileRef => isPlainObject(value) && value['__brand'] === 'FileRef';

export const plugfilerModule = defineFilesModule({
  kind: 'plugin',
  name: '@acme/plugfiler',
  credentials: [],
  plugins: [
    {
      priced: false,
      signature: {
        name: 'copy',
        description: 'Stores a copy of a file.',
        params: [{ name: 'file', type: { kind: 'file' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
  ],
  create: (ctx) => ({
    async invokePlugin({ config }) {
      const handed = config['file'];
      if (!isFile(handed)) throw new Error('copy is handed a file');
      const file = await ctx.files.put(ctx.files.read(handed), { name: `copy-${handed.name ?? 'file'}`, contentType: handed.contentType ?? 'application/octet-stream' });
      return { data: { value: file.name ?? '' } };
    },
  }),
});

export const scopedAdapter = componentScopedAdapter(plugfilerModule, { log, files });
