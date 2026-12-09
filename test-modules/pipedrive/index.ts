// `@lf/pipedrive`: Pipedrive as a module. The host hands it the connection's
// credential (a personal API token) and a fetch; the module builds a client
// per call from them, so a credential edited between calls is read by the next
// one. `ctx.config.baseUrlOverride` (the dev loop's fake) replaces
// api.pipedrive.com.

import { defineModule, type CredentialFields, type ModuleContext } from 'module-kit/define';

import { PipedriveAdapter, type PipedriveClientSource } from './adapter';
import { PipedriveClient, pipedriveCredsParser } from './api_client';
import { PIPEDRIVE_MANIFEST } from './manifest';

const ADD = 'listen-fire credential add --module pipedrive <name>';

/** The client the context's credential reaches Pipedrive with. */
export function pipedriveClientFrom(ctx: ModuleContext): PipedriveClientSource {
  // A host hands back the same fields until the credential changes, so one
  // client serves until then.
  let last: { fields: CredentialFields; client: PipedriveClient } | undefined;
  return async () => {
    const fields = await ctx.credential.fields();
    if (last?.fields === fields) return last.client;
    const parsed = pipedriveCredsParser.safeParse(fields);
    if (!parsed.success) throw new Error(`Pipedrive: the connected credential holds no API token. Add one: ${ADD}.`);
    const baseUrl = ctx.config.baseUrlOverride;
    const client = new PipedriveClient({ apiToken: parsed.data.apiToken, ...(baseUrl !== undefined ? { baseUrl } : {}), fetch: ctx.fetch, log: ctx.log });
    last = { fields, client };
    return client;
  };
}

export const pipedriveModule = defineModule({
  kind: 'adapter',
  name: '@lf/pipedrive',
  manifest: PIPEDRIVE_MANIFEST,
  credentials: [
    {
      name: 'pipedrive',
      kind: 'static',
      fields: [{ name: 'apiToken', label: 'API token (Pipedrive: your avatar, Personal preferences, API)' }],
    },
  ],
  create: (ctx) => new PipedriveAdapter(pipedriveClientFrom(ctx)),
});

export default pipedriveModule;

export * from './adapter';
export * from './api_client';
export * from './manifest';
export * from './schema';
export * from './types';
