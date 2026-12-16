// WhatsApp as a WebAssembly component: the build makes it `dist/whatsapp.wasm`.
// The globals go in first, before WhatsApp's own imports load, and the
// engine's log lines go to the host's log, since a component has no stderr. It
// is not declared in package.json (`lf.component`) yet: file bytes (a media
// download, a media upload) need the host's own file door.

import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { defineWhatsappModule } from './whatsapp_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

// The same host as the Node module (`index.ts`): each install is its own Meta app.
export const adapter = componentAdapter(defineWhatsappModule({ mediaById: true }), { log, baseUrlOverride });
