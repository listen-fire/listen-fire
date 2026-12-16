// WhatsApp as a WebAssembly component: the build makes it `dist/whatsapp.wasm`.
// The globals go in first, before WhatsApp's own imports load, and the
// engine's log lines go to the host's log, since a component has no stderr. It
// declares `files` (`lf.capabilities`), so the host lends each call the doors
// that move a file's bytes as a stream.

import '@listen-fire/module-kit/component/install';

import * as files from 'lf:module/call-files@0.1.0';
import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentScopedAdapter } from '@listen-fire/module-kit/component_entry';
import { formatEngineLogLine, routeEngineLogsTo } from '@listen-fire/engine/public/log';

import { defineWhatsappModule } from './whatsapp_module';

routeEngineLogsTo((line) => log(line.level, formatEngineLogLine(line)));

// The same host as the Node module (`index.ts`): each install is its own Meta app.
export const scopedAdapter = componentScopedAdapter(defineWhatsappModule({ mediaById: true }), { log, files, baseUrlOverride });
