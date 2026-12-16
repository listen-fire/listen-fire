// `@lf/attio` on a Node host: the module of `attio_module.ts`. Served as a Node process it moves no file
// bytes (the kit says so by name); built as a component it does.

import { defineAttioModule } from './attio_module';

export const attioModule = defineAttioModule();

export default attioModule;

export { attioClientFrom, defineAttioModule, handedFileStream } from './attio_module';
export * from './adapter';
export * from './api_client';
export * from './attributes';
export * from './changes';
export * from './field_rejections';
export * from './manifest';
export * from './oauth';
export * from './types';
