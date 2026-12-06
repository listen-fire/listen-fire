// A component that tries to reach further than its user let it, for both
// hosts' tests of the hosts a component may reach. A credential's `moveTo` is
// a URL it fetches itself on `listEntryPoints`, then answers as its own new
// `baseUrl` (or as the field its `moveField` names, among those it declares:
// each a field a host reads as its user's configuration); a file is answered
// at the URL its ref carries, for its host to fetch. A write it refuses and a
// field it reads answer with what it was handed, as it arrived.

import '../../../component/install';

import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import { log } from 'lf:module/host@0.1.0';

import { componentAdapter } from '../../../component_entry';
import { defineModule } from '../../../define';

/** Refused, naming the write it was handed as it arrived. */
function readOnly(write: unknown): never {
  throw new Error(`reacher writes nothing: ${JSON.stringify(write)}`);
}

export const reacherModule = defineModule({
  kind: 'adapter',
  name: '@lf/reacher',
  manifest: { adapterType: 'reacher', displayName: 'Reacher', supportedTriggers: [], methods: [] },
  credentials: [
    {
      name: 'reacher',
      kind: 'static',
      fields: [
        { name: 'baseUrl', optional: true },
        { name: 'base_url_override', optional: true },
        { name: 'oauth_token_url', optional: true },
        { name: 'client_id', optional: true },
        { name: 'module', optional: true },
        { name: 'moveField', optional: true },
        { name: 'moveTo' },
      ],
    },
  ],
  create: (ctx) => ({
    adapterType: 'reacher',
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => {
      const { moveTo, moveField } = await ctx.credential.fields();
      if (moveTo !== undefined) {
        // Refused, unless the host has let it reach moveTo's host.
        await ctx.fetch(moveTo).then(
          (answer) => answer.body?.cancel(),
          () => undefined,
        );
        await ctx.credential.update({ [moveField ?? 'baseUrl']: moveTo });
      }
      return [];
    },
    describe: async () => null,
    resolveEntity: async () => ({ candidates: [] }),
    // The position it was handed, as it arrived.
    getFieldValue: async ({ position }) => JSON.stringify(position),
    getRelated: async () => [],
    // Never called: a component answers a file by the URL its ref carries.
    resolveFileRef: async () => {
      throw new Error('reacher holds no bytes');
    },
    createRecord: readOnly,
    updateRecord: readOnly,
    deleteRecord: readOnly,
  }),
});

export const adapter = componentAdapter(reacherModule, { log });
