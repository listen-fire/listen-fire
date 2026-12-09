// Pipedrive as a WebAssembly component: `pnpm build:component` makes it
// `dist/pipedrive.wasm`. The globals go in first, before Pipedrive's own
// imports load (one of them builds a `TextEncoder` as it loads), and the
// engine's log lines go to the host's log, since a component has no stderr.

import 'module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from 'module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from 'movement-engine/public/log';

import { pipedriveModule } from './index';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const adapter = componentAdapter(pipedriveModule, { log, baseUrlOverride });
