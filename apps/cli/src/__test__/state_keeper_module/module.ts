// The smallest module that keeps state, for `listen-fire modules test` (the test that the command lends it): two
// functions. `keep.remember(text)` reads the key the kit seeded, writes a key of its own and answers what it read;
// `keep.recall(text)` answers whether an earlier call wrote that key. A program that checks the answers proves state
// was lent, written in one call and read in a later one, and that the next program does not see the write.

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
    {
      priced: false,
      pure: false,
      signature: {
        name: 'recall',
        description: 'Answers "kept" if an earlier call kept the text with remember, else "absent".',
        params: [{ name: 'text', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'string' } },
      },
    },
  ],
  create: (ctx) => ({
    async invokePlugin({ name, config }) {
      if (name === 'recall') {
        return { data: { value: (await ctx.kv.get(`remembered/${String(config.text)}`)) === true ? 'kept' : 'absent' } };
      }
      const seeded = await ctx.kv.get('seeded');
      await ctx.kv.set(`remembered/${String(config.text)}`, true);
      return { data: { value: typeof seeded === 'string' ? seeded : 'nothing was seeded' } };
    },
  }),
});
