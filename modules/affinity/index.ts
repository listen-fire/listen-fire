// `@lf/affinity` on a Node host: the module of `affinity_module.ts`. Served as a Node process it moves no file
// bytes (the kit says so by name); built as a component it does.

import { defineAffinityModule } from './affinity_module';

export const affinityModule = defineAffinityModule();

export default affinityModule;

export { affinityClientFrom, defineAffinityModule } from './affinity_module';
export * from './adapter';
export * from './api_client';
export * from './changes';
export * from './common';
export * from './employer_association';
export * from './manifest';
export * from './operations';
export * from './shared';
export * from './types';
export * from './write_failures';
