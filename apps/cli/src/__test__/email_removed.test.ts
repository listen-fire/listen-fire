// `@lf/email` is gone in 0.18: a program that names it gets the tool's ordinary
// error for a module that is not installed, and the same program written for
// the provider's module checks clean. No message of its own explains the
// removal; the changelog and the migration page do.

import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf } from './example';
import { lf as lfAsked, ok } from './interactive';

// A workspace-built listen-fire finds its bundled modules beside its own
// (canonical) path; a worktree's listen-fire may be the main checkout's.
const REPO = resolve(__dirname, '../../../..');
process.env.LF_MODULES_DIR ??= join(REPO, 'modules');
process.env.LF_SERVE_MODULE ??= join(REPO, 'apps/cli/node_modules/.bin/serve-module');

const program = (connection: string): string =>
  [
    `inbox = connect ${connection}`,
    '',
    'function deal(m: <inbox-[:Emails]->>) { return "deal: ${m.Subject}" }',
    '',
    'listen to inbox-[e:Emails WHERE e.Key == "deals"]-> fire deal',
    '',
  ].join('\n');

test('a program that connects @lf/email fails check as for any module that is not installed; written for @lf/resend it checks clean', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'lf-email-removed-'));
  assert.equal(lf(dir, 'init', dir).code, 0);
  assert.match(await ok(lfAsked(dir, ['connect', '@lf/resend', '--webhook-secret', 'whsec_c2VjcmV0'], { answers: ['', ''] })), /connected resend/);
  assert.match(await ok(lfAsked(dir, ['credential', 'add', '--module', 'resend', 'mail'], { answers: ['re_test_key', ''] })), /added mail/);

  writeFileSync(join(dir, 'movements/intake.mvt'), program('`@lf/email`'));
  const removed = lf(dir, 'check');
  assert.equal(removed.code, 1, removed.out);
  assert.match(removed.out, /MOV_NAME_UNRESOLVED '@lf\/email' is no adapter here/);

  writeFileSync(join(dir, 'movements/intake.mvt'), program('`@lf/resend` using mail'));
  const written = lf(dir, 'check');
  assert.equal(written.code, 0, written.out);
});
