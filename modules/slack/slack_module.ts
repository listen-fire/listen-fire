// `@lf/slack`: Slack as a module, with no Node in this file. The host hands it
// the install's credential (a workspace bot token, the workspace id,
// optionally a base URL), a fetch, and its files as streams; the module builds
// the Web API client from them per call, so a credential edited between calls
// is read by the next one. `ctx.config.baseUrlOverride` (the dev loop's fake)
// wins over the credential's own base URL.
//
// One thing a module cannot do alone comes from the host when it has it: the
// model the composition function (`SLACK_MESSAGE`) writes with. Every other
// host runs `slackModule`, which has no model.

import type { FileRef } from 'movement-engine/public/adapter';

import { defineFilesModule, type ModuleContext, type ModuleFileStreams } from 'module-kit/define';

import { SlackAdapter, type SlackSources } from './adapter';
import { SLACK_CALL_SETTING_DECLARATIONS, SLACK_LOOKUP_SETTING_DECLARATIONS, callSettingsFrom, createSlackClient, lookupSettingsFrom, slackCredsParser, type SlackAPIClient } from './api_client';
import { composeSlackMessage, type SlackComposeChat } from './compose';
import { SLACK_MANIFEST } from './manifest';
import { SLACK_READ_LIMIT_DECLARATIONS, readLimitsFrom } from './paged_reads';

/** What a host may give the module beyond its context. */
export interface SlackHosted {
  /** The model the composition function writes with. */
  chat?: SlackComposeChat;
}

/** The adapter's sources over a module context that lends file streams. */
export function slackSourcesWith(ctx: ModuleContext<ModuleFileStreams>, hosted: SlackHosted = {}): SlackSources {
  const { chat } = hosted;
  // The client for the fields last read: a host hands back the same fields
  // until the credential changes, so one parse serves until then.
  let last: { fields: unknown; client: SlackAPIClient | null } | undefined;
  return {
    client: async () => {
      let fields: unknown;
      try {
        fields = await ctx.credential.fields();
      } catch {
        // No credential reachable: the read paths that need Slack answer
        // nothing, and a send refuses by name.
        return null;
      }
      if (last !== undefined && last.fields === fields) return last.client;
      const parsed = slackCredsParser.safeParse(fields);
      const baseUrl = ctx.config.baseUrlOverride ?? (parsed.success ? parsed.data.baseUrl : undefined);
      const client = parsed.success
        ? createSlackClient({
            token: parsed.data.accessToken,
            ...(baseUrl !== undefined ? { baseUrl } : {}),
            fetch: ctx.fetch,
            lookup: lookupSettingsFrom(ctx.config.constructionArgs),
            calls: callSettingsFrom(ctx.config.constructionArgs),
            log: ctx.log,
          })
        : null;
      last = { fields, client };
      return client;
    },
    missingClient: (op) => {
      const which = `no usable Slack credential for team ${ctx.config.tenant} (credentialsId=${ctx.config.credentialRef ?? 'unset'}).`;
      return op === 'streamSlackFileBytes' ? `slack.${op}: ${which}` : `SlackAdapter.${op}: ${which} Connect Slack.`;
    },
    tenant: ctx.config.tenant,
    // Read when a roster is read, so a setting that cannot be read fails that read by name and nothing else.
    get readLimits() {
      return readLimitsFrom(ctx.config.constructionArgs);
    },
    ...(ctx.config.credentialRef !== undefined ? { credentialRef: ctx.config.credentialRef } : {}),
    log: ctx.log,
    fetch: ctx.fetch,
    files: { read: (file) => ctx.files.read(file) },
    compose: async (args) => {
      if (chat === undefined) {
        throw new Error(
          'SlackAdapter.invokeFieldFunction: composing a Slack message needs a model, ' +
            'and this host gives the Slack module none. Write the message text instead.',
        );
      }
      return composeSlackMessage(chat, args);
    },
  };
}

/** The module, over what `hosted` adds to each context. */
export function defineSlackModule(hosted: SlackHosted = {}) {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/slack',
    manifest: SLACK_MANIFEST,
    // How a delivery's lookups are bounded; an operator sets them at connect (`--setting`).
    settings: [...SLACK_LOOKUP_SETTING_DECLARATIONS, ...SLACK_READ_LIMIT_DECLARATIONS, ...SLACK_CALL_SETTING_DECLARATIONS],
    // Adapter protocol 2.6: a channel's messages, a message's reactions,
    // presses and replies arrive with the delivery that announced them
    // (`arrivals`), carrying the channel and message above them (`parents`).
    protocolMinor: 6,
    // The stored payload the platform's Slack installer writes (its own flow:
    // a signed state and comma-joined scopes, not the shared connect flow).
    // A bot token never expires, so the host has nothing to refresh.
    credentials: [
      {
        name: 'slack',
        kind: 'static',
        fields: [
          { name: 'accessToken', label: 'Bot token (xoxb-…)' },
          { name: 'teamId', label: 'Workspace id', secret: false, optional: true },
          { name: 'enterpriseId', label: 'Enterprise id', secret: false, optional: true },
          { name: 'baseUrl', label: 'Base URL', secret: false, optional: true },
        ],
      },
    ],
    // Slack signs every delivery with the app's signing secret (`v0`), and
    // its door answers the one-time `url_verification` challenge unsigned.
    // The same scheme and header the door has always read, so every
    // subscription's URL and Slack's signatures keep working. Its bodies
    // carry the app's legacy verification `token`, never kept with a request.
    inbound: {
      providerKey: 'slack',
      scheme: 'slack_v0',
      signatureHeaders: ['x-slack-signature'],
      intercepts: ['slack_url_verification'],
      redactFields: ['token'],
    },
    create: (ctx) => {
      const adapter = new SlackAdapter(slackSourcesWith(ctx, hosted));
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, { resolveFileRef: (input: { ref: FileRef }) => adapter.download(input) });
    },
  });
}
