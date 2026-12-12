// First, so that the module kit's code finds the globals it needs as it loads.
import '@listen-fire/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { componentAdapter } from '@listen-fire/module-kit/component_entry';

import dictionary from './dictionary';

export const adapter = componentAdapter(dictionary, { log, baseUrlOverride });
