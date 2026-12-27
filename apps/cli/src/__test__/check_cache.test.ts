// The check cache within one command (crates/lf/src/check_cache.rs): a run
// that waits and is woken in the command that started it checks its text
// once. The wake is handed the start's check, checks nothing, and ends as
// it ends without the cache (await_edges.test.ts asserts the same run).

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { join, resolve } from 'node:path';
import { companies, externalPort, project, served } from './example';

const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

test('a run woken in the command that started it is handed the check its start made', async () => {
  const dir = project('await_new');
  const serving = await served(dir, [], { LF_LOG: 'debug' });
  try {
    const crm = `http://127.0.0.1:${externalPort(dir)}`;
    const post = async (route: string, body: unknown) => {
      const response = await fetch(`${crm}${route}`, { method: 'POST', body: JSON.stringify(body) });
      assert.equal(response.status, 200, `${route}: ${await response.clone().text()}`);
    };
    await post('/dev/companies', { Name: 'Osprey' });
    await serving.waitFor(/run .* await_new:discuss parked/);
    // The thread the run wrote: the external numbers companies in the order they are made.
    await post('/dev/comments', { company: 'company-2', text: 'new' });
    await serving.waitFor(/resumed .* await_new:discuss completed/);
    const checks = serving.lines.filter((line) => /its check was/.test(line));
    assert.deepEqual(
      checks.map((line) => line.replace(/^.*its check was /, '')),
      ['of the whole text', 'the one an earlier stretch of this command made (no check)'],
      serving.lines.join('\n'),
    );
    assert.deepEqual(companies(dir), ['Osprey', 'Discuss Osprey', 'Answered new']);
  } finally {
    await serving.stop();
  }
});
