// Granola as a WebAssembly component: `pnpm build:component` makes it
// `dist/granola.wasm`. The globals go in first, before Granola's own imports
// load, and the engine's log lines go to the host's log, since a component
// has no stderr.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { granolaModule } from './index';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const adapter = componentAdapter(granolaModule, { log, baseUrlOverride });
