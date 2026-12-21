import express from 'express';
import { EntityStore } from './store';
import { seedDefaults } from './seed';
import { affinityRoutes } from './routes/affinity';
import { attioRoutes } from './routes/attio';
import { slackRoutes } from './routes/slack';
import { sheetsRoutes } from './routes/sheets';
import { airtableRoutes } from './routes/airtable';
import { granolaRoutes } from './routes/granola';
import { evertraceRoutes } from './routes/evertrace';
import { dealroomRoutes } from './routes/dealroom';
import { emailRoutes } from './routes/email';
import { resendRoutes } from './routes/resend';
import { whatsappRoutes } from './routes/whatsapp';
import { telegramRoutes } from './routes/telegram';
import { webhookRoutes } from './routes/webhook';
import { gdriveRoutes } from './routes/gdrive';
import { gmailRoutes } from './routes/gmail';
import { dropboxRoutes } from './routes/dropbox';
import { oauthRoutes } from './routes/oauth';
import { adminRoutes } from './routes/admin';
import { openAiRoutes } from './routes/openai';
import { geminiRoutes } from './routes/gemini';

const PORT = Number(process.env.FAKE_CHANNELS_PORT || 5556);
// Listening on every address would let this server share a port with another server bound to 127.0.0.1 alone, and that one answers a client that dials 127.0.0.1. So the default is the loopback address; a setup that reaches the fake from another container names the address it listens on.
const HOST = process.env.FAKE_CHANNELS_HOST || '127.0.0.1';

const store = new EntityStore();
console.log('Seeding default data...');
seedDefaults(store);
const app = express();

// 200 MB: a Gmail attachment of 100 MiB seeded as base64 is 133 MB of JSON.
// The bytes of a Drive upload's PUT are a file's, whatever type it states, so
// no body parser reads them before Drive's route keeps them as they came.
const json = express.json({ limit: '200mb' });
const form = express.urlencoded({ extended: true });
const keepsBytes = (req: express.Request): boolean => req.method === 'PUT' && req.path === '/upload/drive/v3/files';
app.use((req, res, next) => (keepsBytes(req) ? next() : json(req, res, next)));
app.use((req, res, next) => (keepsBytes(req) ? next() : form(req, res, next)));

// Mount fake service routes
app.use('/affinity', affinityRoutes(store));
app.use('/attio', attioRoutes(store));
app.use('/slack', slackRoutes(store));
app.use('/sheets', sheetsRoutes(store));
app.use('/airtable', airtableRoutes(store));
app.use('/granola', granolaRoutes(store));
app.use('/evertrace', evertraceRoutes(store));
app.use('/dealroom', dealroomRoutes(store));
app.use('/email', emailRoutes(store));
app.use('/resend', resendRoutes(store));
app.use('/whatsapp', whatsappRoutes(store));
app.use('/telegram', telegramRoutes(store));
app.use('/webhook', webhookRoutes(store));
// googleapis ignores any path prefix on its rootUrl, so Drive mounts at the
// host root (/drive/v3/*, /upload/drive/v3/*) — no collision with the
// service-prefixed routes above.
app.use('/', gdriveRoutes(store));
// Sheets is half of the Google Drive module, which takes one root for both of
// Google's hosts: so Sheets is served at the host root too (/v4/spreadsheets/*
// and the sharing door), beside /sheets for a host that names it there.
app.use('/', sheetsRoutes(store));
// Gmail mounts at the host root for the same reason (/gmail/v1/*), plus its
// own /fake-gmail/* control surface.
app.use('/', gmailRoutes(store));
app.use('/dropbox', dropboxRoutes(store));
app.use('/oauth', oauthRoutes(store));
app.use('/admin', adminRoutes(store));
app.use('/openai/v1', openAiRoutes());
app.use('/gemini', geminiRoutes());

const server = app.listen(PORT, HOST, () => {
  // FAKE_CHANNELS_PORT=0 picks a free port: the line names the one taken.
  const address = server.address();
  const port = address !== null && typeof address === 'object' ? address.port : PORT;
  console.log(`Fake channel server running on http://${HOST.includes(':') ? `[${HOST}]` : HOST}:${port}`);
  console.log('Routes: /affinity, /attio, /slack, /sheets, /airtable, /granola, /evertrace, /dealroom, /email, /resend, /whatsapp, /telegram, /webhook, /gdrive, /gmail, /dropbox, /oauth, /admin, /openai/v1, /gemini');
});
