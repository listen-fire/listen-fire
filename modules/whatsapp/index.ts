// `@lf/whatsapp` on a Node host: the module of `whatsapp_module.ts` with the
// Node-only pieces it needs for file bytes (`node_stream.ts`).

import type { AdapterModuleDefinition, ModuleContext } from 'module-kit/define';

import { WhatsappAdapter as ComponentSafeAdapter, type WhatsappSources } from './adapter';
import {
  WhatsappCloudClient as ComponentSafeClient,
  whatsappNumbers as componentSafeNumbers,
  type WhatsappClientOptions,
  type WhatsappNumbersConfig,
} from './client';
import type { WhatsappInboundSources } from './inbound_check';
import { nodeFileBytes } from './node_stream';
import { InboundWhatsappAdapter as ComponentSafeInboundAdapter, defineWhatsappModule, whatsappSourcesWith, type WhatsappHost } from './whatsapp_module';

// The names below shadow the ones `export *` brings from the files a component
// also loads. A caller that builds them as it did before file bytes moved out of
// the client gets the Node file bytes it always got; only the component's own
// entry (`component.ts`) builds the others.

/** The send client; an upload is built as a Node form unless the caller passes its own. */
export class WhatsappCloudClient extends ComponentSafeClient {
  constructor(creds: ConstructorParameters<typeof ComponentSafeClient>[0], options: WhatsappClientOptions) {
    super(creds, { ...options, uploadBody: options.uploadBody ?? nodeFileBytes.uploadBody });
  }
}

/** The clients of a deployment's numbers; an upload is built as a Node form unless the caller passes its own. */
export function whatsappNumbers(config: WhatsappNumbersConfig): ReturnType<typeof componentSafeNumbers> {
  return componentSafeNumbers({ ...config, uploadBody: config.uploadBody ?? nodeFileBytes.uploadBody });
}

function withNodeHandover(sources: WhatsappSources): WhatsappSources {
  return { ...sources, nodeHandover: sources.nodeHandover ?? nodeFileBytes.handover };
}

/** The adapter; a download is handed to the engine as a Node stream unless the caller passes its own handover. */
export class WhatsappAdapter extends ComponentSafeAdapter {
  constructor(sources: WhatsappSources) {
    super(withNodeHandover(sources));
  }
}

/** The adapter as the module serves it, with the same default. */
export class InboundWhatsappAdapter extends ComponentSafeInboundAdapter {
  constructor(sources: WhatsappSources, inbound: WhatsappInboundSources) {
    super(withNodeHandover(sources), inbound);
  }
}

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

export { defineWhatsappModule, type NodeFileBytes, type WhatsappHost } from './whatsapp_module';
export * from './adapter';
export * from './client';
export * from './handbook_section';
export * from './inbound';
export * from './inbound_check';
export * from './manifest';
export * from './phone';
export * from './types';
