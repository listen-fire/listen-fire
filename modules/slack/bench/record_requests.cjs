// Records what `@slack/web-api` 7.11.0 sends for the 18 Slack calls this
// module makes. The table in `__test__/web_api_requests.unit.test.ts` (the
// `EXPECTED` list: path and form body of each call) was recorded by this
// script, and the test's two clients are held to it.
//
// It runs against commit d7d2363afa, the last commit that has the library.
// Plain JavaScript on purpose: this tree no longer has `@slack/web-api`, so a
// TypeScript file importing it would fail the module's type check.
//
//   git worktree add ../slack-recording d7d2363afa
//   cd ../slack-recording && pnpm install --offline
//   cp <this file> modules/slack/bench/record_requests.cjs
//   node modules/slack/bench/record_requests.cjs
//
// Any other checkout works if `@slack/web-api` 7.11.0 resolves from here
// (for example `NODE_PATH=<pnpm store>/@slack+web-api@7.11.0/node_modules`).
// It prints one JSON line per call: `name`, `path`, `body`, and the headers
// the library set (`authorization`, `content-type`, `accept`, `user-agent`).
// The first three headers equal the test's; `user-agent` and the others the
// host's fetch sets are the differences the test's header lists.

const http = require('node:http');
const { WebClient } = require('@slack/web-api');

const BLOCKS = [
  { type: 'section', text: { type: 'mrkdwn', text: 'Hi *there* & <b>' } },
  { type: 'actions', block_id: 'lf:poll', elements: [{ type: 'button', text: { type: 'plain_text', text: 'Yes' }, value: 'yes' }] },
];

// Same names, same arguments, in the same order as the test's EXPECTED list.
const CALLS = [
  ['auth.test', (api) => api.auth.test()],
  ['users.list limit', (api) => api.users.list({ limit: 1000 })],
  ['users.list empty', (api) => api.users.list({})],
  ['users.info', (api) => api.users.info({ user: 'U1' })],
  ['conversations.list', (api) => api.conversations.list({ types: 'public_channel,private_channel', limit: 1000 })],
  ['conversations.list cursor', (api) => api.conversations.list({ types: 'public_channel', limit: 1000, cursor: 'dGVhbTpD=' })],
  ['conversations.info', (api) => api.conversations.info({ channel: 'C1' })],
  ['conversations.members', (api) => api.conversations.members({ channel: 'C1' })],
  ['conversations.history window', (api) => api.conversations.history({ channel: 'C1', limit: 200, oldest: '1700000000.000100', latest: '1700000100.000100', cursor: 'abc' })],
  ['conversations.history one', (api) => api.conversations.history({ channel: 'C1', latest: '1700.1', oldest: '1700.1', inclusive: true, limit: 1 })],
  ['conversations.replies', (api) => api.conversations.replies({ channel: 'C1', ts: '1700.1', limit: 200 })],
  ['conversations.join', (api) => api.conversations.join({ channel: 'C1' })],
  ['chat.postMessage text', (api) => api.chat.postMessage({ channel: 'C1', text: 'héllo wörld & more=1+2 \u{1F600}\nline', unfurl_links: false, unfurl_media: false })],
  ['chat.postMessage blocks thread', (api) => api.chat.postMessage({ channel: 'C1', thread_ts: '1700.1', text: 'fallback', blocks: BLOCKS, unfurl_links: false, unfurl_media: false })],
  ['reactions.add', (api) => api.reactions.add({ channel: 'C1', timestamp: '1700.1', name: 'thumbsup' })],
  ['files.info', (api) => api.files.info({ file: 'F1' })],
  ['files.getUploadURLExternal', (api) => api.files.getUploadURLExternal({ filename: 'a b.csv', length: 12 })],
  ['files.completeUploadExternal', (api) => api.files.completeUploadExternal({ channel_id: 'C1', thread_ts: '1700.1', initial_comment: 'see attached', files: [{ id: 'F9', title: 'a b.csv' }] })],
];

async function main() {
  const seen = [];
  const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      seen.push({ path: req.url, body, headers: req.headers });
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end('{"ok":true}');
    });
  });
  await new Promise((listening) => server.listen(0, '127.0.0.1', listening));
  const api = new WebClient('xoxb-recording', { slackApiUrl: `http://127.0.0.1:${server.address().port}/` });
  for (const [name, run] of CALLS) {
    seen.length = 0;
    await run(api);
    if (seen.length !== 1) throw new Error(`${name}: ${seen.length} requests`);
    const [{ path, body, headers }] = seen;
    console.log(JSON.stringify({ name, path, body, headers: { authorization: headers.authorization, 'content-type': headers['content-type'], accept: headers.accept, 'user-agent': headers['user-agent'] } }));
  }
  server.closeAllConnections();
  server.close();
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
