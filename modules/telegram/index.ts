// `@lf/telegram` on a Node host: the module of `telegram_module.ts`. Served as a Node process it moves no file
// bytes (the kit says so by name); built as a component it does.

import { defineTelegramModule } from './telegram_module';

export const telegramModule = defineTelegramModule();

export default telegramModule;

export { defineTelegramModule, telegramSourcesWith } from './telegram_module';
export * from './adapter';
export * from './handbook_section';
export * from './inbound';
export * from './manifest';
export * from './types';
export * from './write';
