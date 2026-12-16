// Slack as a WebAssembly component: the build makes it `dist/slack.wasm`.
// The globals go in first, before Slack's own imports load, and the engine's
// log lines go to the host's log, since a component has no stderr. It is not
// declared in package.json (`lf.component`) yet: file bytes (a download and an
// upload) need the host's own file door.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { defineSlackModule } from './slack_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

export const adapter = componentAdapter(defineSlackModule(), { log, baseUrlOverride });
