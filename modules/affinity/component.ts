// Affinity as a WebAssembly component: `pnpm build:component` makes it
// `dist/affinity.wasm`. The globals go in first, before Affinity's own imports
// load, and the engine's log lines go to the host's log, since a component
// has no stderr. The component declares `files` (`lf.capabilities`), so the
// host lends each call the doors that move a file's bytes as a stream.

import '@listen-fire/module-kit/component/install';

import * as files from 'lf:module/call-files@0.1.0';
import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentScopedAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { defineAffinityModule } from './affinity_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const scopedAdapter = componentScopedAdapter(defineAffinityModule(), { log, baseUrlOverride, files });
