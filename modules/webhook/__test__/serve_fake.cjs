// The fake sender for the module test kit (`lf.kit.fake`). Prints `listening <url>` once it answers.
//
// A webhook module reaches no vendor: it only receives. So the fake answers no
// request of the module's; it makes the deliveries the kit asks for by name
// (`fakeMakes`, POST /lf-kit/deliveries/<name>), signed with the kit's webhook
// secret the way the credential the kit connects says (hmac-sha256, hex, in
// x-signature).

const { createHmac } = require('node:crypto');
const { createServer } = require('node:http');

// Test values the kit's `lf.kit.credential.answers` and `deliveries.webhookSecret` hold too.
const HEADER = 'x-signature';

const BODY = JSON.stringify({ id: 'evt_kit_1', amount: 42, currency: 'eur' });

function delivery(secret, body = BODY) {
  const signature = createHmac('sha256', secret).update(body).digest('hex');
  return { headers: { 'content-type': 'application/json', [HEADER]: signature }, body };
}

/** The deliveries this fake makes, by the name the kit asks for. */
const deliveries = {
  signed: ({ secret }) => delivery(secret),
  // The same body, signed with another secret: the module refuses it.
  bad_signature: () => delivery('not-the-kit-secret'),
};

function readBody(request) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
    request.on('error', reject);
  });
}

function answer(response, status, body) {
  response.writeHead(status, { 'content-type': 'application/json', 'content-length': Buffer.byteLength(body) });
  response.end(body);
}

const server = createServer(async (request, response) => {
  const path = new URL(request.url, 'http://fake').pathname;
  if (request.method === 'POST' && path.startsWith('/lf-kit/deliveries/')) {
    const make = deliveries[path.slice('/lf-kit/deliveries/'.length)];
    if (make === undefined) return answer(response, 404, JSON.stringify({ error: 'this fake makes no delivery of that name' }));
    const told = JSON.parse(await readBody(request));
    return answer(response, 200, JSON.stringify(make({ secret: told.webhookSecret })));
  }
  answer(response, 404, JSON.stringify({ message: 'Not found' }));
});

server.listen(0, '127.0.0.1', () => {
  console.log(`listening http://127.0.0.1:${server.address().port}`);
});
