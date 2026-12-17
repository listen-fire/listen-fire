// Gmail as a WebAssembly component: the build makes it `dist/gmail.wasm`.
// The globals go in first, before Gmail's own imports load, and the engine's
// log lines go to the host's log, since a component has no stderr. It declares
// `files` (`lf.capabilities`) so that a read of an attachment reaches the
// module, which refuses it by name (`attachments.ts`) until the bytes move.

import '@listen-fire/module-kit/component/install';

import * as files from 'lf:module/call-files@0.1.0';
import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentScopedAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { defineGmailModule } from './gmail_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const scopedAdapter = componentScopedAdapter(defineGmailModule(), { log, files, baseUrlOverride });
