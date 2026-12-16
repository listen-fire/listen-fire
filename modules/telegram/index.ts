// `@lf/telegram` on a Node host: the module of `telegram_module.ts` with the
// Node-only piece it needs for file bytes (`node_stream.ts`).

import type { ModuleContext } from 'module-kit/define';

import { TelegramAdapter as ComponentSafeAdapter, type TelegramSources } from './adapter';
import { nodeFileBytes } from './node_stream';
import { defineTelegramModule, telegramSourcesWith } from './telegram_module';

// The name below shadows the one `export *` brings from the file a component
// also loads. A caller that builds it as it did before file bytes moved out of
// the adapter gets the Node download it always got; only the component's own
// entry (`component.ts`) builds the other.

/** The adapter; a download is handed to the engine as a Node stream unless the caller passes its own handover. */
export class TelegramAdapter extends ComponentSafeAdapter {
  constructor(sources: TelegramSources) {
    super({ ...sources, nodeHandover: sources.nodeHandover ?? nodeFileBytes.handover });
  }
}

/** The adapter's sources over a module context, with the Node file bytes. */
export function telegramSourcesFrom(ctx: ModuleContext): TelegramSources {
  return telegramSourcesWith(ctx, nodeFileBytes);
}

export const telegramModule = defineTelegramModule(nodeFileBytes);

export default telegramModule;

export { defineTelegramModule, type NodeFileBytes } from './telegram_module';
export * from './adapter';
export * from './handbook_section';
export * from './inbound';
export * from './manifest';
export * from './types';
export * from './write';
