// A test that starts the tool without naming a modules list must not reach a public host.

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { NO_MODULES_LIST } from './lf_bin';

test('a tool test that names no modules list gets a loopback address nothing listens on', () => {
  assert.equal(process.env.LF_MODULES_LIST, NO_MODULES_LIST);
  assert.match(NO_MODULES_LIST, /^http:\/\/127\.0\.0\.1:\d+\//);
});
