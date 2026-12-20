# @lf/telegram

Telegram as a module: the messages a bot receives, the replies and direct messages it sends, and the files that come on
a message. Install it with `listen-fire add @lf/telegram`; `listen-fire connect @lf/telegram` takes the bot's token from @BotFather.

The credential has two optional fields: `botToken`, the bot's token, and `baseUrl`, the address of the Telegram Bot API (empty means Telegram's own). The module reaches `api.telegram.org`.

## A first program

```
tg = connect `@lf/telegram` using my_bot
listen to tg-[m:Messages WHERE m.Text == "ping"]-> fire pong { write m-[:Replies]-> { Text: "pong" } }
```

Each message that says `ping` gets the reply `pong`.

## Writes

- **A new message.** ``write tg-[:Messages]-> { `Chat Id`: "42", Text: "…" }`` sends to that chat. `Chat Id` is required, and `listen-fire check` refuses a write without it.
- **A reply.** `write m-[:Replies]-> { Text: "…" }` threads under the message `m` and takes its chat from it. A reply is its own record type, `Reply`, which has no writable `Chat Id`, so `listen-fire check` refuses a reply that names one. The module still refuses both mistakes when a program runs, for a host that does not check.
- **What a program reads is unchanged.** A listen on `Messages` still delivers a `Message`, with the same fields.

## Files

The module is built as a WebAssembly component and declares `files`, so listen-fire lends each call a way to move a
file's bytes as a stream.

- **Read a file.** A message's `Attachments` hold the documents, photos, voice notes and audio files it carries. A program
  reads one's text with `File.read(attachment.File)`, or passes the file on to another system. Telegram's answer is
  stored by listen-fire as it arrives, in pieces, and the module never holds the whole file. Telegram lets a bot
  download a file of up to 20 MB.
- **The size.** The module gives listen-fire the size Telegram states for the file. A download that ends at another
  length fails to store, and listen-fire says the file's name and both lengths.
- **The bot token.** Telegram's file address holds the bot token, so no error, log line or answer the module makes says
  the address. A failed download says which file and the status.
- **Sending a file.** A Telegram send carries no file, so nothing here sends one. Put a link in the `Text`.
- **Served by Node.** A Telegram module served as a Node process cannot read a file's bytes in this release; built as a
  component it can.

## Testing the module

`listen-fire modules test .`, run in this folder, runs the programs in `kit-writes/` and the deliveries in `kit-deliveries/` against a fake Telegram.
