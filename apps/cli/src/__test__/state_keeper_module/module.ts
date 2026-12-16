// The smallest module that keeps state, for `listen-fire modules test` (the test that the command lends it): one
// function, `keep.remember(text)`, reads the key the kit seeded, writes a key of its own and answers what it read.
// It fails the call if the host refuses either, so a program that checks the answer proves state was lent.

import { defineModule } from '../../../../../packages/module-kit/define';

export const stateKeeperModule = defineModule({
  kind: 'plugin',
  name: '@lf/state-keeper',
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  plugins: [
    {
      priced: false,
      pure: false,
      signature: {
        name: 'remember',
        description: 'Answers the value kept under "seeded", after keeping the text under a key of its own.',
        params: [{ name: 'text', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
  ],
  create: (ctx) => ({
    async invokePlugin({ config }) {
      const seeded = await ctx.kv.get('seeded');
      await ctx.kv.set(`remembered/${String(config.text)}`, true);
      return { data: { value: typeof seeded === 'string' ? seeded : 'nothing was seeded' } };
    },
  }),
});
