// The catalog entry `@lf/pdf` emits for `render` (no record input), as the
// module kit produced it at commit b5cac04c5d, before a record input kept its
// members. The literal below was computed once by running that commit's
// `plugin_spec.ts` over `PDF_PLUGINS`; a change to how the kit projects an
// input that is not a record must leave it as it is.

import { pluginSpecsOf } from 'engine-contracts/plugin_spec';
import { PDF_PLUGINS } from 'movement-engine/public/plugins';

it('emits the catalog entry it emitted before a record input kept its members', () => {
  expect(JSON.parse(JSON.stringify(pluginSpecsOf([...PDF_PLUGINS])))).toEqual({
    render: {
      args: ['text', 'pageSize', 'margin', 'name'],
      priced: false,
      argTypes: { text: 'text', pageSize: { kind: 'enum', options: ['a4', 'letter'] }, margin: 'number', name: 'text' },
      requiredArgs: ['text'],
      effects: {},
      output: { kind: 'value', type: 'file' },
      description: 'Draw plain text as a PDF file. A character the default writer has no glyph for prints as "?", with a warning on the run.',
    },
  });
});
