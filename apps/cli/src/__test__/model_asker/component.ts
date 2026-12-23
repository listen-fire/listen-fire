import '../../../../../packages/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import { call } from 'lf:module/host-models@0.1.0';

import { componentAdapter } from '../../../../../packages/module-kit/component_entry';
import { askerModule } from './module';

export const adapter = componentAdapter(askerModule, { log, baseUrlOverride, models: call });
