// `@lf/slack` on a Node host: the module of `slack_module.ts` with the
// Node-only piece it needs for file bytes (`node_stream.ts`).

import type { AdapterModuleDefinition, ModuleContext } from 'module-kit/define';

import { SlackAdapter as ComponentSafeAdapter, type SlackSources } from './adapter';
import { nodeFileBytes } from './node_stream';
import { defineSlackModule, slackSourcesWith, type SlackHosted } from './slack_module';

// The name below shadows the one `export *` brings from the file a component
// also loads. A caller that builds it as it did before file bytes moved out of
// the adapter gets the Node download it always got; only the component's own
// entry (`component.ts`) builds the other.

/** The adapter; a download is handed to the engine as a Node stream unless the caller passes its own handover. */
export class SlackAdapter extends ComponentSafeAdapter {
  constructor(sources: SlackSources) {
    super({ ...sources, nodeHandover: sources.nodeHandover ?? nodeFileBytes.handover });
  }
}

/** The adapter's sources over a module context, with the Node file bytes. */
export function slackSourcesFrom(ctx: ModuleContext, hosted: SlackHosted = {}): SlackSources {
  return slackSourcesWith(ctx, { hosted, node: nodeFileBytes });
}

/** The module, over what `hosted` adds to each context. */
export function slackModuleWith(hosted: SlackHosted): AdapterModuleDefinition {
  return defineSlackModule({ hosted, node: nodeFileBytes });
}

export const slackModule = slackModuleWith({});

export default slackModule;

export { defineSlackModule, type NodeFileBytes, type SlackHosted } from './slack_module';
export * from './adapter';
export * from './api_client';
export * from './compose';
export * from './handbook_section';
export * from './history_window';
export * from './inbound';
export * from './manifest';
export * from './mentions';
export * from './read_graph';
export * from './types';
export * from './write';
