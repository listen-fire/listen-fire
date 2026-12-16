---
"@listen-fire/telegram": minor
---

Telegram now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a file that comes on a Telegram message with `File.read`, or pass it on, up to the 20 MB Telegram lets a bot download.

A download hands Telegram's answer to listen-fire as it arrives, in pieces, together with the size Telegram states. The module never holds the file, and the answer to `resolveFileRef` is "stored as this file". A download that Telegram cuts short, or that ends at another length than it stated, fails to store and listen-fire names the file and both lengths. Before, the module turned the download into a Node stream, which a component cannot do, and refused to move file bytes as a component.

Telegram's file address holds the bot token. A failed download says which file and the status, and the token is taken out of every error, cause and log line the module makes. The answer carries no address for listen-fire to fetch.

Telegram's sends carry no file, so none changed.

### Breaking

- `TelegramAdapter.resolveFileRef` is now `TelegramAdapter.download`, and answers `{ source, size, contentType }`. `telegramModule` still answers `resolveFileRef` to the host.
- `telegramSourcesFrom` is gone. `telegramSourcesWith` replaces it and takes a module context that lends file streams.
- `node_stream.ts` is gone, and so is the Node stream the module made from a download.
- A module served by Node cannot read or create a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.
