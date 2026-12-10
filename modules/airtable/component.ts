// Airtable as a WebAssembly component: `pnpm build:component` makes it
// `dist/airtable.wasm`. The globals go in first, before Airtable's own
// imports load (one of them builds a `TextEncoder` as it loads), and the
// engine's log lines go to the host's log, since a component has no stderr.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { airtableModule } from './index';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const adapter = componentAdapter(airtableModule, { log, baseUrlOverride });
