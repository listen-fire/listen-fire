// `@lf/attio` on a Node host: the module of `attio_module.ts` with the
// Node-only pieces it needs for file bytes (`node_stream.ts`).

import type { ModuleContext } from 'module-kit/define';

import { AttioAdapter as ComponentSafeAdapter, type AttioHost } from './adapter';
import { AttioAPIClient as ComponentSafeClient, getAttioClient as componentSafeClient, type AttioClientOptions } from './api_client';
import { attioClientFrom as componentSafeClientFrom, defineAttioModule } from './attio_module';
import { nodeFileBytes } from './node_stream';

// The names below shadow the ones `export *` brings from the files a component
// also loads. A caller that builds them as it did before file bytes moved out of
// the client and the adapter gets the Node file bytes it always got; only the
// component's own entry (`component.ts`) builds the others.

/** The client; an upload is built as a Node form unless the caller passes its own. */
export class AttioAPIClient extends ComponentSafeClient {
  constructor(creds: ConstructorParameters<typeof ComponentSafeClient>[0], options: AttioClientOptions = {}) {
    super(creds, { ...options, prepareUpload: options.prepareUpload ?? nodeFileBytes.prepareUpload });
  }
}

/** The client for a token; an upload is built as a Node form unless the caller passes its own. */
export function getAttioClient(accessToken: string, baseUrl?: string, options: AttioClientOptions = {}): AttioAPIClient {
  return componentSafeClient(accessToken, baseUrl, { ...options, prepareUpload: options.prepareUpload ?? nodeFileBytes.prepareUpload });
}

/** The adapter; a download is handed to the engine as a Node stream unless the caller passes its own handover. */
export class AttioAdapter extends ComponentSafeAdapter {
  constructor(host: AttioHost) {
    super({ ...host, node: host.node ?? nodeFileBytes });
  }
}

/** The client the context's credential reaches Attio with, with the Node file bytes. */
export function attioClientFrom(ctx: ModuleContext, node = nodeFileBytes): () => Promise<AttioAPIClient> {
  return componentSafeClientFrom(ctx, node);
}

export const attioModule = defineAttioModule(nodeFileBytes);

export default attioModule;

export { defineAttioModule } from './attio_module';
export * from './adapter';
export * from './api_client';
export * from './attributes';
export * from './changes';
export * from './field_rejections';
export type { AttioNodeFileBytes, AttioPrepareUpload, AttioUploadSource } from './file_bytes';
export * from './manifest';
export * from './oauth';
export * from './types';
