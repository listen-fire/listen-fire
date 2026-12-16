// `@lf/dropbox` on a Node host: the module of `dropbox_module.ts` with the one
// Node-only piece it needs, handing a download to the engine as a Node stream.

import { defineDropboxModule } from './dropbox_module';
import { nodeStreamOf } from './node_stream';

export const dropboxModule = defineDropboxModule({ nodeStream: nodeStreamOf });

export default dropboxModule;

export * from './adapter';
export * from './api_client';
export { dropboxClientFrom, defineDropboxModule } from './dropbox_module';
export * from './manifest';
export * from './schema';
export * from './types';
