// The fake vendor for the module test kit (`lf.kit.fake`). It takes no request of the module's: the module sends the vendor nothing.
// It makes the deliveries the module's kit block names (`POST /lf-kit/deliveries/<name>`), as the vendor would sign them:
//   - `signed`: a note to reply to, signed with the secret the kit gives;
//   - `signed_nostate`: the same for a note the module replies to without keeping anything;
//   - `bad_signature`: the same note signed with another secret.
// It refuses to make one for an address that is not the kit's own proxy in front of it: the module is lent that address, so the kit must ask with it.
// Prints `listening <url>` once it answers.

const { createHmac } = require('node:crypto');
const { createServer } = require('node:http');

const MADE = {
  signed: { id: 'note-1', secretSuffix: '' },
  signed_nostate: { id: 'nostate-1', secretSuffix: '' },
  bad_signature: { id: 'note-1', secretSuffix: '-another' },
};

createServer(async (request, response) => {
  const chunks = [];
  for await (const chunk of request) chunks.push(chunk);
  const path = (request.url ?? '').split('?')[0];
  const name = path.startsWith('/lf-kit/deliveries/') ? path.slice('/lf-kit/deliveries/'.length) : undefined;
  const made = name === undefined ? undefined : MADE[name];
  if (made === undefined) return response.writeHead(404).end('{}');
  const { baseUrl, webhookSecret } = JSON.parse(Buffer.concat(chunks).toString('utf8'));
  const base = new URL(baseUrl);
  if (base.pathname !== '/v1' || base.port === String(request.socket.localPort)) {
    return response.writeHead(400, { 'content-type': 'application/json' }).end(JSON.stringify({ error: `the delivery is made for the proxy in front of the fake, at its /v1: ${baseUrl}` }));
  }
  const body = JSON.stringify({ notes: [{ id: made.id, text: 'reply to me' }] });
  const signature = createHmac('sha256', `${webhookSecret}${made.secretSuffix}`).update(body).digest('hex');
  response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ headers: { 'content-type': 'application/json', 'x-kit-signature': `sha256=${signature}` }, body }));
}).listen(0, '127.0.0.1', function listening() {
  console.log(`listening http://127.0.0.1:${this.address().port}/v1`);
});
