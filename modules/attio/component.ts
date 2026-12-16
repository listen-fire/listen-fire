// Attio as a WebAssembly component: `pnpm build:component` makes it
// `dist/attio.wasm`. The globals go in first, before Attio's own imports
// load, and the engine's log lines go to the host's log, since a component
// has no stderr. It is not declared in package.json (`lf.component`) yet: a
// file has no Node stream, Blob or form here, so file bodies wait for the
// host's own file door.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { defineAttioModule } from './attio_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const adapter = componentAdapter(defineAttioModule(), { log, baseUrlOverride });
