// A field read off a list reads every record in it: at any depth of nested
// lists, and past members that are absent. The checker types both reads as
// reaching every record; the run must answer what it promised.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { companies, lf, project } from './example';

test('a field read off a list reads every record in it, at any depth and past absent members', () => {
  const dir = project('list_reads');
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 0, checked.out);
  const run = lf(dir, 'run', '--event', 'events/company_created.json');
  assert.equal(run.code, 0, run.out);
  assert.deepEqual(companies(dir), ['absent 1 nested 2 walked 0']);
});
