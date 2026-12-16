// `@lf/whatsapp` on a Node host: the module of `whatsapp_module.ts` with the
// Node-only pieces it needs for file bytes (`node_stream.ts`).

import type { AdapterModuleDefinition, ModuleContext } from 'module-kit/define';

import type { WhatsappSources } from './adapter';
import { nodeFileBytes } from './node_stream';
import { defineWhatsappModule, whatsappSourcesWith, type WhatsappHost } from './whatsapp_module';

/** The adapter's sources over a module context, with the Node file bytes. */
export function whatsappSourcesFrom(ctx: ModuleContext, host: WhatsappHost = {}): WhatsappSources {
  return whatsappSourcesWith(ctx, host, nodeFileBytes);
}

/** `@lf/whatsapp` for a host that knows what `host` says. */
export function whatsappModuleWith(host: WhatsappHost): AdapterModuleDefinition {
  return defineWhatsappModule(host, nodeFileBytes);
}

/** The module for a host with no shared number and no exposed files, where
 *  each install is its own Meta app (listen-fire). */
export const whatsappModule = whatsappModuleWith({ mediaById: true });

export default whatsappModule;

export { InboundWhatsappAdapter, defineWhatsappModule, type NodeFileBytes, type WhatsappHost } from './whatsapp_module';
export * from './adapter';
export * from './client';
export * from './handbook_section';
export * from './inbound';
export * from './inbound_check';
export * from './manifest';
export * from './phone';
export * from './types';
