import '../../../../../packages/module-kit/component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';

import { componentAdapter } from '../../../../../packages/module-kit/component_entry';
import { hostLimitsModule } from './module';

export const adapter = componentAdapter(hostLimitsModule({ hostLimits: false }), { log, baseUrlOverride });
