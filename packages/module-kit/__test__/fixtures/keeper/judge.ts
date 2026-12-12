// A module that offers a pure function and keeps state, for the test that a
// function judged for an arrival is lent no state: `judge.marks(text)` tries
// to write a key named after its argument and says in its log what the host
// answered, then answers true.

import { defineModule } from '../../../define';

export const judgeModule = defineModule({
  kind: 'plugin',
  name: '@lf/judge',
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  plugins: [
    {
      priced: false,
      pure: true,
      signature: {
        name: 'marks',
        description: 'True, after trying to write a key named after the text.',
        params: [{ name: 'text', type: { kind: 'string' }, required: true }],
        dataDependency: 'none',
        additions: {},
        effects: {},
        output: { kind: 'value', type: { kind: 'boolean' } },
      },
    },
  ],
  create: (ctx) => ({
    async invokePlugin({ config }) {
      const key = `judged/${String(config.text)}`;
      const write = await ctx.kv.set(key, true).then(
        () => 'ok',
        (error: unknown) => (error instanceof Error ? error.message : String(error)),
      );
      ctx.log.info(`judge marks write=${write}`);
      return { data: { value: true } };
    },
  }),
});
