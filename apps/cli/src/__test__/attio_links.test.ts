// `link` and `unlink` of records the run read, through `@lf/attio` against the
// fake Attio. A person created in Attio arrives on People's Changes; the
// function walks to the person and to the company `Acme`, and links the person
// to it: `listen-fire check` is clean, the delivered event runs, `runs show`
// holds the link, and the fake holds the person's company. Two functions run
// by `listen-fire run` link a person found by `only(…)`, tested first, and
// unlink the two found by walks. `listen-fire check` refuses a list or a value
// at an end, an end that may be absent and is not tested, and a record of
// another connection.

import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { attioProject, createRecord, deliver, fakeChannels, records, until, valueOf, type AttioRecord, type Fake } from './attio_fixture';
import { lf as lfSync, served } from './example';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');

const HEAD = `import { \`@lf/attio\` as attio } from adapters
import { henry_attio } from credentials

crm = connect attio using henry_attio
`;

// Each person created is linked to Acme: both ends are records the run read.
const JOINED = `${HEAD}
function joined(c: <crm-[:PersonChange]->>) {
  c-[p:Person]-> {
    crm-[co:Companies WHERE co.Name == "Acme"]-> {
      link p -[:Company]-> co
    }
  }
}

listen to crm-[:People]->-[c:Changes WHERE c.Kind == "created"]-> fire joined
`;

const TESTED = `${HEAD}
function tested(run: <manual-[:Invocations]->>) {
  p = only(crm-[x:People WHERE x.\`Job Title\` == "Partner"]->)
  co = only(crm-[y:Companies WHERE y.Name == "Beta"]->)
  if (p != null) {
    if (co != null) {
      link p -[:Company]-> co
    }
  }
}

listen to manual-[:Invocations]-> fire tested
`;

const PARTED = `${HEAD}
function parted(run: <manual-[:Invocations]->>) {
  crm-[x:People WHERE x.\`Job Title\` == "Partner"]-> {
    crm-[y:Companies WHERE y.Name == "Beta"]-> {
      unlink x -[:Company]-> y
    }
  }
}

listen to manual-[:Invocations]-> fire parted
`;

/** A function a manual run fires, `body` its lines. */
const manual = (name: string, body: string, head = HEAD) => `${head}
function ${name}(run: <manual-[:Invocations]->>) {
${body}
}

listen to manual-[:Invocations]-> fire ${name}
`;

const REFUSED: Array<{ name: string; program: string; code: string; says: RegExp }> = [
  {
    name: 'many',
    program: manual('many', '  cos = crm-[:Companies]->\n  crm-[x:People]-> {\n    link x -[:Company]-> cos\n  }'),
    code: 'MOV_LINK_END_NOT_RECORD',
    says: /'cos' is a list of/,
  },
  {
    name: 'value',
    program: manual('value', '  crm-[x:People]-> {\n    t = x.`Job Title`\n    link x -[:Company]-> t\n  }'),
    code: 'MOV_LINK_END_NOT_RECORD',
    says: /'t' is text; a link joins two records/,
  },
  {
    name: 'untested',
    program: manual('untested', '  co = only(crm-[y:Companies WHERE y.Name == "Beta"]->)\n  crm-[x:People]-> {\n    link x -[:Company]-> co\n  }'),
    code: 'MOV_ABSENT_REQUIRED',
    says: /'co'/,
  },
  {
    name: 'elsewhere',
    program: manual(
      'elsewhere',
      '  co = only(other_crm-[y:Companies WHERE y.Name == "Beta"]->)\n  if (co != null) {\n    crm-[x:People]-> {\n      link x -[:Company]-> co\n    }\n  }',
      `${HEAD}other_crm = connect attio using henry_attio\n`,
    ),
    code: 'MOV_LINKED_TYPE_MISMATCH',
    says: /'co' is/,
  },
];

const companyOf = (person: AttioRecord | undefined) => (person?.values['parent_object'] ?? []).map((v) => v['target_record_id']);
const personTitled = async (fake: Fake, title: string) => (await records(fake, 'people')).find((p) => valueOf(p, 'job_title') === title);

/** Every run `listen-fire runs` lists, as `runs show --json` prints it. */
function shown(dir: string): string[] {
  const listed = JSON.parse(lfSync(dir, 'runs', '--json').out) as { runs: Array<{ runId: string }> };
  return listed.runs.map((r) => lfSync(dir, 'runs', 'show', r.runId, '--json').out);
}

test('a person who arrives is linked to the company a walk finds: check, a delivered event, runs show, the fake', async () => {
  const fake = await fakeChannels();
  try {
    const { dir, port } = await attioProject(fake, 'attio-links');
    writeFileSync(join(dir, 'movements/joined.mvt'), JOINED);
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const acme = await createRecord(fake, 'companies', { name: 'Acme' });
    const serving = await served(dir, ['--port', String(port)]);
    try {
      await serving.waitFor(/^attio \(Changes, edge-[0-9a-f]+\): registered webhook fake-webhook-\d+ for the arrivals on Changes at /);
      const ada = await createRecord(fake, 'people', { name: 'Ada', job_title: 'Engineer' });
      assert.deepEqual((await deliver(fake, { event_type: 'record.created', id: { object_id: 'people', record_id: ada.id.record_id } })).map((d) => d.status), [200]);
      const ran = () => serving.lines.filter((l) => /^run \S+ joined:joined completed$/.test(l)).length;
      await until(() => ran() === 1 || serving.lines.some((l) => / joined:joined failed/.test(l)), serving.lines);
      assert.equal(ran(), 1, serving.lines.join('\n'));
    } finally {
      await serving.stop();
    }
    assert.deepEqual(companyOf(await personTitled(fake, 'Engineer')), [acme.id.record_id]);
    const runs = shown(dir);
    assert.equal(runs.length, 1, runs.join('\n'));
    const link = `"action":"link","committed":true,"values":{},"link":{"edgeName":"Company","toRecordType":"Companies","toExternalId":"${acme.id.record_id}"}`;
    assert.ok(runs[0]!.includes(link), runs[0]);
  } finally {
    await fake.stop();
  }
});

test('listen-fire run links a tested only(…) end and unlinks two walked ends; check refuses a list, a value, an untested end and another connection', async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await attioProject(fake, 'attio-link-runs');
    writeFileSync(join(dir, 'movements/tested.mvt'), TESTED);
    writeFileSync(join(dir, 'movements/parted.mvt'), PARTED);
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    for (const refused of REFUSED) {
      writeFileSync(join(dir, `movements/${refused.name}.mvt`), refused.program);
      const found = lfSync(dir, 'check');
      assert.notEqual(found.code, 0, `${refused.name}: ${found.out}`);
      assert.ok(found.out.includes(refused.code), `${refused.name}: ${found.out}`);
      assert.match(found.out, refused.says, `${refused.name}: ${found.out}`);
      writeFileSync(join(dir, `movements/${refused.name}.mvt`), '');
    }

    const beta = await createRecord(fake, 'companies', { name: 'Beta' });
    await createRecord(fake, 'people', { name: 'Grace', job_title: 'Partner' });
    const linked = lfSync(dir, 'run', 'tested');
    assert.equal(linked.code, 0, linked.out);
    assert.deepEqual(companyOf(await personTitled(fake, 'Partner')), [beta.id.record_id]);

    const unlinked = lfSync(dir, 'run', 'parted');
    assert.equal(unlinked.code, 0, unlinked.out);
    assert.deepEqual(companyOf(await personTitled(fake, 'Partner')), []);

    const runs = shown(dir);
    assert.ok(runs.some((r) => r.includes('"action":"link"')), runs.join('\n'));
    assert.ok(runs.some((r) => r.includes('"action":"unlink"')), runs.join('\n'));
  } finally {
    await fake.stop();
  }
});
