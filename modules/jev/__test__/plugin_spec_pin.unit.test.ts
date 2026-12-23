// The catalog entries `@lf/jev` emits for its plugins (no record input among
// them), as the module kit produced them at commit b5cac04c5d, before a record
// input kept its members. The literal below was computed once by running that
// commit's `plugin_spec.ts` over `JEV_PLUGINS`; a change to how the kit
// projects an input that is not a record must leave it as it is.

import { pluginSpecsOf } from 'engine-contracts/plugin_spec';

import { JEV_PLUGINS } from '../plugins';

it('emits the catalog entries it emitted before a record input kept its members', () => {
  expect(JSON.parse(JSON.stringify(pluginSpecsOf([...JEV_PLUGINS])))).toEqual({
    score: {
      args: ['subject', 'question'],
      priced: true,
      argTypes: { subject: 'json', question: 'text' },
      requiredArgs: ['subject', 'question'],
      effects: { ai: true },
      output: { kind: 'value', type: 'number' },
      description: 'How likely a statement about the subject is true, from 0 to 1, from Jev: a fast, cheap judge that answers with a probability and writes no text.',
    },
    classify: {
      args: ['subject', 'labels', 'question'],
      priced: true,
      argTypes: { subject: 'json', labels: { kind: 'list', of: 'text' }, question: 'text' },
      requiredArgs: ['subject', 'labels', 'question'],
      effects: { ai: true },
      output: { kind: 'record', fields: { label: 'text', confidence: 'number' } },
      description: 'Which of a few labels fits the subject, with how sure Jev is: a fast, cheap judge that picks one label and writes no text.',
    },
  });
});
