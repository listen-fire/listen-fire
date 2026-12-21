// Google Drive (with Sheets) as a WebAssembly component: the build makes it
// `dist/google-drive.wasm`. The globals go in first, before the module's own
// imports load, and the engine's log lines go to the host's log, since a
// component has no stderr. It declares `state` and `files` (`lf.capabilities`):
// the connection's grants are the host's kept state, lent to each call, and a
// file's bytes move through the host's file store as a stream.

import '@listen-fire/module-kit/component/install';

import * as files from 'lf:module/call-files@0.1.0';
import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentScopedAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { googleDriveModule } from './drive_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const scopedAdapter = componentScopedAdapter(googleDriveModule, { log, files, baseUrlOverride });
