// The fake Mailgun for the module test kit (`lf.kit.fake`). Prints `listening <url>` once it answers.
//
// Mailgun keeps an inbound message's attachments behind its API, at
// /v3/domains/<domain>/messages/<key>/attachments/<n>, read with HTTP Basic
// auth over the API key; this fake serves that path at its root, where the
// module looks for it on the origin it is lent. The shared fake services
// (@listen-fire/fake-channels) have no Mailgun storage, so this fake is a
// plain server of its own.
//
// It also makes the deliveries the kit asks for by name (`fakeMakes`,
// POST /lf-kit/deliveries/<name>): Mailgun's store route form post, signed
// now with the kit's webhook secret, its attachment link on the origin of the
// address the module is lent (the kit's own, on a port chosen at run time).

const { createHmac, randomBytes } = require('node:crypto');
const { createServer } = require('node:http');

// The kit's test values, as `lf.kit.credential.answers` types them.
const API_KEY = 'kit-mailgun-key';
const DOMAIN = 'mg.kit.test';
const MESSAGE_KEY = 'kit-message-1';
const ATTACHMENT = Buffer.from('Hello from the kit');

const attachmentPath = `/v3/domains/${DOMAIN}/messages/${MESSAGE_KEY}/attachments/0`;

function signed(secret, fields) {
  const timestamp = String(Math.floor(Date.now() / 1000));
  const token = randomBytes(16).toString('hex');
  const signature = createHmac('sha256', secret).update(timestamp + token).digest('hex');
  return { ...fields, timestamp, token, signature };
}

/** A message posted to inbox+kit@<domain>, with one attachment at `link`. */
function message(link) {
  return {
    recipient: `inbox+kit@${DOMAIN}`,
    sender: 'ada@example.test',
    from: 'Ada <ada@example.test>',
    subject: 'Kit file',
    'body-plain': 'See the attached file.',
    'Message-Id': '<kit-1@example.test>',
    attachments: JSON.stringify([{ url: link, 'content-type': 'text/plain', name: 'hello.txt', size: ATTACHMENT.length }]),
  };
}

/** The deliveries this fake makes, by the name the kit asks for. */
const deliveries = {
  // Signed now, its attachment on the lent origin's storage path.
  signed_with_attachment: ({ origin, secret }) => signed(secret, message(`${origin}${attachmentPath}`)),
  // The same post, signed with another key: the module refuses it.
  bad_signature: ({ origin }) => signed('not-the-kit-secret', message(`${origin}${attachmentPath}`)),
};

function readBody(request) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
    request.on('error', reject);
  });
}

function answer(response, status, body, type = 'application/json') {
  response.writeHead(status, { 'content-type': type, 'content-length': Buffer.byteLength(body) });
  response.end(body);
}

const server = createServer(async (request, response) => {
  const path = new URL(request.url, 'http://fake').pathname;
  if (request.method === 'POST' && path.startsWith('/lf-kit/deliveries/')) {
    const make = deliveries[path.slice('/lf-kit/deliveries/'.length)];
    if (make === undefined) return answer(response, 404, JSON.stringify({ error: 'this fake makes no delivery of that name' }));
    const told = JSON.parse(await readBody(request));
    const form = make({ origin: new URL(told.baseUrl).origin, secret: told.webhookSecret });
    return answer(response, 200, JSON.stringify({ headers: { 'content-type': 'application/x-www-form-urlencoded' }, body: new URLSearchParams(form).toString() }));
  }
  if (request.method === 'GET' && path === attachmentPath) {
    if (request.headers.authorization !== `Basic ${Buffer.from(`api:${API_KEY}`).toString('base64')}`) return answer(response, 401, 'Forbidden', 'text/plain');
    response.writeHead(200, { 'content-type': 'text/plain', 'content-length': ATTACHMENT.length });
    return response.end(ATTACHMENT);
  }
  answer(response, 404, JSON.stringify({ message: 'Not found' }));
});

server.listen(0, '127.0.0.1', () => {
  console.log(`listening http://127.0.0.1:${server.address().port}`);
});
