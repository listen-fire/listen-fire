// The hop from a list entry up to the organisation it sits on, under listen-fire:
// a program narrows an organisation's `List Entries` to the Master Deals List
// by `listName`, then steps from that entry to its `Organization`. The list's
// own type declares that edge holds one record or none, and the type the
// `List Entries` edge lands on declares no edges. `listen-fire check` types the hop
// as one organisation or none; `listen-fire run` must return one organisation, so a
// field read through it is the field's text and a text test on it sees it.

import assert from 'node:assert/strict';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { affinityProject, fakeAffinity } from './affinity_fixture';
import { lf } from './example';

const MOVEMENT = (body: string) => `import { affinity } from adapters
import { Affinity } from credentials

crm = connect affinity using Affinity

function \`Deal Date\` (run: <manual-[:Invocations]->>) {
  veltha = only(crm-[o:\`Organization\` WHERE o.\`Name\` == run.Text]->)
  if (veltha == null) { fail("no Veltha") }
  deal = only(veltha-[le:\`List Entries\` WHERE le.\`listName\` == "Master Deals List"]->)
  if (deal == null) { fail("no entry") }
${body}
}
listen to manual-[:Invocations]-> fire \`Deal Date\`
`;

test('the hop from a narrowed list entry to its organisation returns one organisation', async () => {
  const fake = await fakeAffinity(mkdtempSync(join(tmpdir(), 'lf-affinity-fake-')));
  try {
    const cases: Array<[string, RegExp]> = [
      ['  return { d: deal-[:Organization]->?.Domain }', /returned \{"d":"veltha\.example"\}/],
      [
        '  org = deal-[:Organization]->\n  if (org != null) { return { i: Text.includes(org.Domain, "veltha") } }\n  return { i: false }',
        /returned \{"i":true\}/,
      ],
    ];
    for (const [body, returned] of cases) {
      const dir = affinityProject(fake, MOVEMENT(body));
      const checked = lf(dir, 'check');
      assert.equal(checked.code, 0, checked.out);
      const ran = lf(dir, 'run', 'Deal Date', '--text', 'Veltha');
      assert.equal(ran.code, 0, ran.out);
      assert.match(ran.out, returned, ran.out);
    }
  } finally {
    await fake.stop();
  }
});
