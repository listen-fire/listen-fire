// The fake Resend for the module test kit (`lf.kit.fake`): the shared fake
// services (@listen-fire/fake-channels), Resend's routes under /resend, behind
// a small front server of this module's own. Prints `listening <url>` once it answers.
//
// The front server makes the deliveries the kit asks for by name
// (`fakeMakes`, POST /lf-kit/deliveries/<name>): it seeds the received email
// in the shared fake, then answers Resend's `email.received` notification,
// Svix signed now with the kit's webhook secret. Every other request goes to
// the shared fake as it came, its Host header kept, so the download link
// Resend's attachment list gives is on the address the module is lent.
//
// The shared fake runs in this process, not as a child: the kit stops a fake
// by killing it, and a child would outlive that. Its data lives in a folder of
// its own, so each start is a fresh account; a folder left by a killed fake is
// removed by the next start.

const { createHmac, randomUUID } = require('node:crypto');
const { mkdirSync, readdirSync, rmSync } = require('node:fs');
const { createServer, request: forward } = require('node:http');
const { tmpdir } = require('node:os');
const { join } = require('node:path');

const parent = join(tmpdir(), 'lf-resend-kit-fake');
mkdirSync(parent, { recursive: true });
for (const name of readdirSync(parent)) {
  const pid = Number(name);
  let alive = false;
  try {
    process.kill(pid, 0);
    alive = true;
  } catch {
    // No such process: its fake is gone.
  }
  if (!alive) rmSync(join(parent, name), { recursive: true, force: true });
}
const own = join(parent, String(process.pid));
mkdirSync(own, { recursive: true });
process.chdir(own);

const EMAIL_ID = 'kit-email-1';
const ATTACHMENT = Buffer.from('Hello from the kit');

/** Svix's headers for `body`, signed at `seconds` with a `whsec_` secret. */
function svixHeaders(secret, body, seconds) {
  const id = `msg_${randomUUID()}`;
  const timestamp = String(seconds);
  const key = Buffer.from(secret.replace(/^whsec_/, ''), 'base64');
  const signature = createHmac('sha256', key).update(`${id}.${timestamp}.${body}`).digest('base64');
  return { 'content-type': 'application/json', 'svix-id': id, 'svix-timestamp': timestamp, 'svix-signature': `v1,${signature}` };
}

function notification() {
  return JSON.stringify({ type: 'email.received', created_at: new Date().toISOString(), data: { email_id: EMAIL_ID } });
}

async function seed(upstream) {
  const response = await fetch(`${upstream}/resend/_seed/received`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      id: EMAIL_ID,
      from: 'Ada <ada@example.test>',
      to: ['inbox+kit@kit.test'],
      subject: 'Kit file',
      text: 'See the attached file.',
      attachments: [{ id: 'kit-attachment-1', filename: 'hello.txt', content_type: 'text/plain', content: ATTACHMENT.toString('base64') }],
    }),
  });
  if (!response.ok) throw new Error(`seeding answered HTTP ${response.status}: ${await response.text()}`);
}

const nowSeconds = () => Math.floor(Date.now() / 1000);

/** The deliveries this fake makes, by the name the kit asks for. */
const deliveries = {
  // The notification of an email with one attachment, signed now.
  signed_with_attachment: async ({ upstream, secret }) => {
    await seed(upstream);
    const body = notification();
    return { headers: svixHeaders(secret, body, nowSeconds()), body };
  },
  // The same notification, signed ten minutes ago: the module refuses it, past Svix's five minutes.
  stale: async ({ secret }) => {
    const body = notification();
    return { headers: svixHeaders(secret, body, nowSeconds() - 600), body };
  },
};

function readBody(request) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => resolve(Buffer.concat(chunks)));
    request.on('error', reject);
  });
}

function answer(response, status, body) {
  response.writeHead(status, { 'content-type': 'application/json', 'content-length': Buffer.byteLength(body) });
  response.end(body);
}

function front(upstream) {
  const target = new URL(upstream);
  return createServer(async (request, response) => {
    const path = new URL(request.url, 'http://fake').pathname;
    if (request.method === 'POST' && path.startsWith('/lf-kit/deliveries/')) {
      const make = deliveries[path.slice('/lf-kit/deliveries/'.length)];
      if (make === undefined) return answer(response, 404, JSON.stringify({ error: 'this fake makes no delivery of that name' }));
      const told = JSON.parse((await readBody(request)).toString('utf8'));
      try {
        return answer(response, 200, JSON.stringify(await make({ upstream, secret: told.webhookSecret })));
      } catch (error) {
        return answer(response, 500, JSON.stringify({ error: String(error) }));
      }
    }
    const passed = forward({ host: target.hostname, port: target.port, method: request.method, path: request.url, headers: request.headers }, (upstreamAnswer) => {
      response.writeHead(upstreamAnswer.statusCode ?? 502, upstreamAnswer.headers);
      upstreamAnswer.pipe(response);
    });
    passed.on('error', (error) => answer(response, 502, JSON.stringify({ error: String(error) })));
    request.pipe(passed);
  });
}

// The kit shows what a fake prints; the shared fake's own lines are left out. Errors still show.
const log = console.log;
console.log = (...args) => {
  const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(String(args[0]))?.[1];
  if (port === undefined) return;
  const server = front(`http://127.0.0.1:${port}`);
  server.listen(0, '127.0.0.1', () => log(`listening http://127.0.0.1:${server.address().port}/resend`));
};
process.env.FAKE_CHANNELS_PORT = '0';
require('@listen-fire/fake-channels/bin/fake-channels.cjs');
