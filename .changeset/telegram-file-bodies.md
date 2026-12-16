---
"@listen-fire/telegram": patch
---

Telegram now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a file that comes on a Telegram message with `File.read`, or pass it on, up to the 20 MB Telegram lets a bot download.

A download hands Telegram's answer to listen-fire as it arrives, in pieces, together with the size Telegram states. The module never holds the file, and the answer to `resolveFileRef` is "stored as this file". A download that Telegram cuts short, or that ends at another length than it stated, fails to store and listen-fire names the file and both lengths. Before, the module turned the download into a Node stream, which a component cannot do, and refused to move file bytes as a component.

Telegram's file address holds the bot token. A failed download says which file and the status, and the token is taken out of every error, cause and log line the module makes. The answer carries no address for listen-fire to fetch.

`node_stream.ts` is gone, and `TelegramAdapter.resolveFileRef` is now `TelegramAdapter.download`, which answers `{ source, size, contentType }`; `telegramModule` answers `resolveFileRef` as before. Served as a Node process the module can no longer move file bytes: the first use fails with `files are served to a module built as a component in this release`. Telegram's sends carry no file, so none changed.
