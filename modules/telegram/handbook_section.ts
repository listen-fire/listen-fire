// Telegram's conceptual authoring documentation — doc tier 3: what an author
// should know about Telegram BEFORE instantiating it. Assembled into the
// automation handbook as the `system:telegram` chapter, and bound by the same
// contract as every hand-written chapter (consumer-neutral prose, no internal
// vocabulary, every runnable example backed by a checked probe).
//
// A button is taught as a `url` button that opens a link: `callback(…)` retired
// at 0.13, and a `callback_data` tap has nothing to hand its payload to until
// Telegram reports its taps as Interactions, in Slack's shape.

import type { AdapterManifest } from 'movement-engine/public/adapter';

type HandbookSection = NonNullable<AdapterManifest['handbookSection']>;

export const TELEGRAM_HANDBOOK_SECTION: HandbookSection = {
  title: 'Telegram — bot chats, keyboards, and acting in the chat',
  content: `## Telegram — bot chats, keyboards, and acting in the chat

A Telegram message is written along an edge: \`-[:Messages]->\` off the connection, which sends a direct message to the chat named in \`Chat Id\`, or \`-[:Replies]->\` off a message that arrived, which threads under it and takes its chat from that message. Four things about Telegram are worth settling before you build one: what a send can carry, how little the bot can see, what runs when a message arrives, and how a keyboard turns a message into something a person can act on with one tap.

### what-a-send-carries

\`\`\`
write tg-[:Messages]-> { \`Chat Id\`: "42", Text: "The nightly run finished clean." }
\`\`\`

\`Text\` is the message, and it is required — a send carries no file, so anything you would have attached goes in the words or in a link inside them. (Media coming the other way is ordinary: read it off \`msg-[:Attachments]->.File\`, with \`File.read\` for its text or by passing the file on. Telegram lets a bot download a file of up to 20 MB.)

The write above sends into chat 42. A private chat's id is the person's Telegram user id, and Telegram delivers to it only once that person has started the bot, so the first message to a person has to come from them. A message that arrived shows the id in its \`Chat Id\`.

### what-the-bot-can-see

Far less than "a chat app" suggests. In a one-to-one chat with the bot it sees every message sent to it. In a group it sees only direct replies to it and messages that @-mention it. It has no access to a person's other conversations at all — Telegram at large is never read.

So the natural framing is the bot chat as a deliberate capture channel: someone messages the bot, or forwards something to it, and that is the trigger surface. Never promise "everything posted in a group": that needs the bot's owner to turn privacy mode off, which the shared built-in bot cannot do — only somebody running their own bot can. Both facts change what is possible, so say them out loud while someone is describing what they want.

### running-when-a-message-arrives

\`\`\`
listen to tg-[m:Messages WHERE m.\`Chat Id\` == "42"]-> fire log_it

function log_it(m: <tg-[:Messages]->>) {
  write m-[:Replies]-> { Text: "Got it: \${m.Text}" }
}
\`\`\`

A listen on \`Messages\` runs once per message the bot receives, the message itself as the parameter: read its \`Text\`, \`Sender Username\` and the rest straight off it, and reply under it. Telegram cannot list chats, so a listen narrows to one by the message's own \`Chat Id\` (a private chat's is the person's user id), or takes every chat the bot is in by leaving the WHERE out. Only plain messages arrive: an edited message, a channel post and a button tap run nothing.

### keyboards-are-verbatim

\`Reply Markup\` is Telegram's own \`reply_markup\`, exactly as its documentation spells it, handed over unchanged. Nothing wraps it, renames its keys, or looks inside it — so a malformed keyboard surfaces as a loud Telegram error when the run sends it, not when you save. It is a single object, and the buttons live in rows inside it:

\`\`\`
write tg-[:Messages]-> {
  \`Chat Id\`: "42"
  Text: "Deploy is ready."
  \`Reply Markup\`: {
    inline_keyboard: [
      [ { text: "Release notes", url: "\${release.Url}" } ]
    ]
  }
}
\`\`\`

\`inline_keyboard\` is a list of ROWS and each row is a list of buttons, so two buttons in one row sit side by side and two rows of one stack vertically. A keyboard rides along with whatever else the message carries; nothing on a Telegram send excludes it.

### a-button-that-opens-a-link

A button either opens a link (\`url\`) or hands a payload back to the bot (\`callback_data\`). A tap on a \`callback_data\` button reaches no run, so the button that does something is a \`url\` button: the tap opens the link.

\`\`\`
write msg-[:Replies]-> {
  Text: "The report is ready."
  \`Reply Markup\`: {
    inline_keyboard: [ [ { text: "Open the report", url: "https://example.com/report" } ] ]
  }
}
\`\`\`

Put the bare link in the message text as well, so it is still there wherever the buttons are not.

### Common mistakes

- **A flat list of buttons.** \`inline_keyboard\` is rows, so every button belongs inside a row list — a flat list is a Telegram error, not a single row.
- **A button with no link in it.** The keyboard looks right and a tap does nothing. A \`url\` button needs the link it opens.
- **Attaching a file to a send.** There is no field for one — put a link in the \`Text\`.
- **Expecting a keyboard to capture a date or free text.** Telegram buttons carry only what you wired in. Collect anything the person has to fill in on a page of your own, behind a \`url\` button.
- **Expecting a bad keyboard to fail at save time.** Its contents are passed through untouched; Telegram is the one that validates them, at run time.
- **Promising every message in a group.** What the bot sees depends on privacy mode and on being addressed.
- **Sending to a chat the bot was never in.** Telegram refuses a message to a person who has not started the bot, and the run fails with Telegram's own error.
- **Naming a chat on a reply.** A reply takes its chat from the message it answers, so \`listen-fire check\` refuses a \`Chat Id\` on it.
- **Leaving the chat off a new message.** A write to \`-[:Messages]->\` needs its \`Chat Id\`, and \`listen-fire check\` refuses one without it.`,
  engineClaims: [
    {
      construct: 'a Telegram url button that opens a link, written on a reply',
      status: 'runs',
      probe: `
tg = connect \`@lf/telegram\` using team_telegram

function send_report(msg: <tg-[:Messages]->>) {
  write msg-[:Replies]-> {
    Text: "The report is ready."
    \`Reply Markup\`: {
      inline_keyboard: [ [ { text: "Open the report", url: "https://example.com/report" } ] ]
    }
  }
}

listen to tg-[:Messages]-> fire send_report
`,
    },
    {
      construct: 'a direct message written to a chat id',
      status: 'runs',
      probe: `
tg = connect \`@lf/telegram\` using team_telegram

function tell_ops(msg: <tg-[:Messages]->>) {
  write tg-[:Messages]-> { \`Chat Id\`: "42", Text: "Heard: \${msg.Text}" }
}

listen to tg-[:Messages]-> fire tell_ops
`,
    },
  ],
};
