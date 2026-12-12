// A component that keeps state, for the test of the kit's build of the
// `adapter-component-state` world.

import '../../../component/install';

import { log } from 'lf:module/host@0.1.0';

import { componentScopedAdapter } from '../../../component_entry';
import { defineModule } from '../../../define';

export const scopedAdapter = componentScopedAdapter(defineModule({ kind: 'plugin', name: '@acme/stater', credentials: [], plugins: [], create: () => ({ async invokePlugin() { return { data: {} }; } }) }), { log });
