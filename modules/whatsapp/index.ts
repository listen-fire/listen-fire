// `@lf/whatsapp` on a Node host: the module of `whatsapp_module.ts`. Served as a Node process it moves no file
// bytes (the kit says so by name); built as a component it does.

import { defineWhatsappModule, type WhatsappHost } from './whatsapp_module';

/** `@lf/whatsapp` for a host that knows what `host` says. */
export function whatsappModuleWith(host: WhatsappHost) {
  return defineWhatsappModule(host);
}

/** The module for a host with no shared number and no exposed files, where
 *  each install is its own Meta app (listen-fire). */
export const whatsappModule = whatsappModuleWith({ mediaById: true });

export default whatsappModule;

export { InboundWhatsappAdapter, defineWhatsappModule, whatsappSourcesWith, type WhatsappHost } from './whatsapp_module';
export * from './adapter';
export * from './client';
export * from './handbook_section';
export * from './inbound';
export * from './inbound_check';
export * from './manifest';
export * from './media_download';
export * from './phone';
export * from './types';
