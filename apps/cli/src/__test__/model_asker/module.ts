// A plugin that asks the host's models role for one answer: `name-it` (`asker.nameIt` in a program) sends the
// name it is given and answers the model's reply. Both builds of it (component.ts declares `models`,
// undeclared_component.ts does not) ask the same way, so a test sees what the declaration alone changes.

import { defineModule } from '../../../../../packages/module-kit/define';

export const askerModule = defineModule({
  kind: 'plugin',
  name: '@acme/asker',
  credentials: [],
  plugins: [
    {
      priced: false,
      signature: {
        name: 'name-it',
        description: 'The reply of the models role to the name.',
        params: [{ name: 'name', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
  ],
  create: (ctx) => ({
    invokePlugin: async ({ config }) => ({
      text: await ctx.models.chat({ label: 'asker.name-it', system: 'Name it', userMessage: String(config.name) }),
    }),
  }),
});
