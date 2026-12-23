// A plugin that asks the host's models role for one answer: `name-it` (`asker.nameIt` in a program) sends the
// name it is given and answers the model's reply; `is-named` (`asker.isNamed`, pure, so a listen's filter may call
// it) sends the name and answers true whatever the reply, so a test sees an ask made while the host judges a listen;
// `ask-twice` (`asker.askTwice`) asks twice inside one call and answers both replies, so a test sees what the second
// ask carries after the first was charged; `ask-then-fail` (`asker.askThenFail`) asks once and then fails, so a test
// sees what becomes of the ask's cost when the call it was made in fails; `ask-five` (`asker.askFive`) makes five
// asks at once inside one call, so a test sees how many a host lets one module have in flight.
// Both builds of it (component.ts declares `models`, undeclared_component.ts does not) ask the same way, so a test
// sees what the declaration alone changes.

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
    {
      priced: false,
      pure: true,
      signature: {
        name: 'is-named',
        description: 'Whether the name is one the models role names (it always says so).',
        params: [{ name: 'name', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'boolean' } },
      },
    },
    {
      priced: false,
      signature: {
        name: 'ask-twice',
        description: 'Both replies of the models role to the name, asked one after the other.',
        params: [{ name: 'name', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
    {
      priced: false,
      signature: {
        name: 'ask-then-fail',
        description: 'Asks the models role once, then fails.',
        params: [{ name: 'name', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
    {
      priced: false,
      signature: {
        name: 'ask-five',
        description: 'Five replies of the models role to the name, asked all at once.',
        params: [{ name: 'name', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
  ],
  create: (ctx) => ({
    invokePlugin: async ({ name, config }) => {
      if (name === 'ask-five') {
        const asked = [1, 2, 3, 4, 5].map((n) => ctx.models.chat({ label: `asker.ask-five.${n}`, system: 'Name it', userMessage: String(config.name) }));
        return { text: (await Promise.all(asked)).join(' / ') };
      }
      const text = await ctx.models.chat({ label: `asker.${name}`, system: 'Name it', userMessage: String(config.name) });
      if (name === 'ask-then-fail') throw new Error(`asked, answered "${text}", and failed after`);
      if (name === 'ask-twice') return { text: `${text} / ${await ctx.models.chat({ label: 'asker.ask-twice.again', system: 'Name it', userMessage: String(config.name) })}` };
      return name === 'is-named' ? { data: { value: true } } : { text };
    },
  }),
});
