// A walk the engine limits reads only the pages it needs: run by
// `listen-fire run` against a module that pages (paged_module), read back with
// `listen-fire runs show`. The module declares `Items` in ascending `N`, and the
// walk asks for the first three by that order.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { lf, project } from './example';

// The project: the paged module beside the fake crm, one function walking
// `Items` as `walk` says, failing with what it returned so the run prints it.
function pagedProject(walk: string) {
  const dir = project();
  const folder = join(dir, 'externals/paged');
  mkdirSync(folder);
  copyFileSync(resolve(__dirname, 'paged_module/serve.mjs'), join(folder, 'serve.mjs'));
  writeFileSync(join(folder, 'lf-external.yaml'), 'name: paged\nkind: adapter\ncommand: [node, serve.mjs]\n');
  rmSync(join(dir, 'movements/companies.mvt'));
  writeFileSync(
    join(dir, 'movements/earliest.mvt'),
    `import { acme_crm, paged } from adapters
import { acme } from credentials

crm = connect acme_crm using acme
src = connect paged

function earliest(company: <crm-[:Company]->>) {
  names = ${walk} {
    return c.Name
  }
  fail(Text.join(names, ", "))
}

listen to crm-[:Company]-> fire earliest
`,
  );
  return { dir, folder };
}

test('a walk the engine limits reads one page of eight, and runs show says so', () => {
  const { dir, folder } = pagedProject('src-[c:Items ORDER BY c.N LIMIT 3]->');
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);

  const ran = lf(dir, 'run', '--event', 'events/company_created.json', '--record', 'none');
  assert.match(ran.out, /Item 0, Item 1, Item 2/, ran.out);
  const pages = readFileSync(join(folder, 'pages.jsonl'), 'utf8').trim().split('\n');
  assert.equal(pages.length, 1, 'one page of the eight the module holds');

  const runId = /run (\S+) earliest:earliest failed/.exec(ran.out)?.[1];
  assert.ok(runId !== undefined, ran.out);
  const shown = lf(dir, 'runs', 'show', runId);
  assert.match(shown.out, /block src-\[c:Items[^\n]*\]->: 3 landings, read in 1 page\n/, shown.out);
});

// The WHERE is the engine's (the module declares no filter of its own): it
// keeps items 3 and up, so the first page of five holds two of the three and
// the second the third.
test('a walk with a WHERE reads the pages its kept records need, and answers the same records', () => {
  const { dir, folder } = pagedProject('src-[c:Items WHERE c.N >= 3 ORDER BY c.N LIMIT 3]->');
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);

  const ran = lf(dir, 'run', '--event', 'events/company_created.json', '--record', 'none');
  assert.match(ran.out, /Item 3, Item 4, Item 5/, ran.out);
  const pages = readFileSync(join(folder, 'pages.jsonl'), 'utf8').trim().split('\n');
  assert.equal(pages.length, 2, 'two pages of the eight the module holds');

  const runId = /run (\S+) earliest:earliest failed/.exec(ran.out)?.[1];
  assert.ok(runId !== undefined, ran.out);
  const shown = lf(dir, 'runs', 'show', runId);
  assert.match(shown.out, /block src-\[c:Items[^\n]*\]->: 3 landings, read in 2 pages\n/, shown.out);
});
