// Gmail as a WebAssembly component: the build makes it `dist/gmail.wasm`.
// The globals go in first, before Gmail's own imports load, and the engine's
// log lines go to the host's log, since a component has no stderr. It does not
// declare `files`: attachments are refused by name (`attachments.ts`).

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentScopedAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { defineGmailModule } from './gmail_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const scopedAdapter = componentScopedAdapter(defineGmailModule(), { log, baseUrlOverride });
