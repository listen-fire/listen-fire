// Dropbox as a WebAssembly component: `pnpm build:component` makes it
// `dist/dropbox.wasm`. The globals go in first, before Dropbox's own imports
// load, and the engine's log lines go to the host's log, since a component
// has no stderr. It is not declared in package.json (`lf.component`) yet: a
// download has no Node stream here, so file bodies wait for the host's own
// file door.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { defineDropboxModule } from './dropbox_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const adapter = componentAdapter(defineDropboxModule({}), { log, baseUrlOverride });
