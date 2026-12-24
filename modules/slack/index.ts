// `@lf/slack` on a Node host: the module of `slack_module.ts`. Served as a
// Node process it moves no file bytes (the kit says so by name); built as a
// component it does.

import { defineSlackModule } from './slack_module';

export const slackModule = defineSlackModule();

export default slackModule;

export { defineSlackModule, slackSourcesWith } from './slack_module';
export * from './adapter';
export * from './api_client';
export * from './file_bodies';
export * from './handbook_section';
export * from './history_window';
export * from './inbound';
export * from './manifest';
export * from './paged_reads';
export * from './mentions';
export * from './read_graph';
export * from './types';
export * from './write';
