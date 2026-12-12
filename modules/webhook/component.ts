// Webhook as a WebAssembly component: `pnpm build:component` makes it
// `dist/webhook.wasm`. The globals go in first, before Webhook's own imports
// load, and the engine's log lines go to the host's log, since a component
// has no stderr.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { webhookModule } from './index';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const adapter = componentAdapter(webhookModule, { log, baseUrlOverride });
