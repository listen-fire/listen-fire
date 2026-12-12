// The module every load time draw fixture shares: it answers what its top
// level drew or was refused, after a short wait so a draw scheduled as it loaded
// has run by then. Each fixture's own file draws as it loads, in one way.

import '../../../component/install';

import { baseUrlOverride, log } from 'lf:module/host@0.1.0';
import type { PluginDeclaration } from 'engine-contracts';

import { componentAdapter } from '../../../component_entry';
import { defineModule } from '../../../define';

/** What the fixture's load time draw came to. */
export const report: { drawn?: string; refused?: string; tried?: string[]; loadWait?: string; callWait?: string } = {};

/** The draw, kept whether it gave a value or was refused. */
export function drawAndKeep(): void {
  try {
    report.drawn = crypto.randomUUID();
  } catch (error) {
    report.refused = error instanceof Error ? error.message : String(error);
  }
}

const REPORT: PluginDeclaration = {
  priced: false,
  signature: {
    name: 'report',
    description: 'Answers what was drawn as the module loaded.',
    params: [],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'string' }, description: 'JSON of what the load time draw came to.' },
  },
};

export const loaddrawModule = defineModule({
  kind: 'plugin',
  name: '@acme/loaddraw',
  credentials: [],
  plugins: [REPORT],
  create: () => ({
    async invokePlugin() {
      await new Promise((resolve) => setTimeout(resolve, 50));
      return { data: { value: JSON.stringify(report) } };
    },
  }),
});

export const adapter = componentAdapter(loaddrawModule, { log, baseUrlOverride });
