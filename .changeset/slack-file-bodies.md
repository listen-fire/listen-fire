---
"@listen-fire/slack": minor
---

Slack now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a file shared on a message with `File.read`, or pass it on, and a message can post a file from another system or an earlier step, up to listen-fire's limit of 100 MiB for one file.

A download makes two requests: `files.info` describes the file, then the module fetches the private link Slack names, both with the bot token. The module hands the link's body to listen-fire as it arrives, in pieces, with the size and type `files.info` states, and never holds the file. The token goes to a link only when it is `https` on `files.slack.com`, or on the origin of the API base URL the module was given; a link on any other host, another port, or with a name and password in it is refused by name before any request, and a redirect from the link is refused, since it would carry the token, and a redirect from a Web API request is not followed either. Slack answers a link it will not serve with an HTML page, so a link that answers HTML where the file's own type is not HTML fails by name and stores nothing, as does a download that ends at another length than `files.info` states. A 401 or 403 names the `@lf/slack` credential to reconnect. Neither the token nor the link appears in a failure's text, its causes or a log line: the text names the file and the link's host.

An upload asks for an upload address with the stored file's length (`files.getUploadURLExternal`), posts the file to it as one request that declares its length and carries no `Authorization` header, then completes it to the channel (`files.completeUploadExternal`). The address is used only on the same two origins as a download. The module reads the file from listen-fire's store again for each attempt. A file value with no length (one made from a web address) is refused as not applied, before any request, and the text says to pass a file that came from a module or was stored. Nothing is in the channel until the upload is completed, so a failure to get the address, to use it, or to post the bytes is reported as not applied, whatever the status. The post of the bytes is sent again after a server error or a lost answer, as a read is. A failure of the completion follows the write rule: a refusal by Slack is not applied, and any other failure may have been applied.

`lf.reaches` gains `files.slack.com`.

### Breaking

- `SlackAdapter.resolveFileRef` is now `SlackAdapter.download`, and answers `{ source, size, contentType }`. `slackModule` still answers `resolveFileRef` to the host.
- `SlackSources` no longer takes `readFile` or `nodeHandover`; it takes `files` (`{ read(file) }`, the stored file's bytes as chunks) and its `fetch` is the host's streaming fetch. `SlackWriteHost` takes `files` where it took `readFile`.
- `SlackHosted.readFile` is gone: listen-fire stores a file from another system before a write is sent, and the module reads it with `ctx.files.read`.
- `NodeFileHandover`, `NodeFileBytes`, `nodeFileBytes` and `NO_FILE_BYTES_IN_A_COMPONENT` are gone, with `file_bytes.ts` and `node_stream.ts`. `slackSourcesFrom` and `readFileFromContext` are gone; `slackSourcesWith(ctx, hosted)` takes a module context that lends file streams and `SlackHosted` as its second argument, and `defineSlackModule(hosted)` takes `SlackHosted` where it took `{ hosted, node }`.
- `SlackAdapter` is no longer replaced by a Node subclass in `index`.
- A file made in a program from a web address is no longer uploaded: it has no length, so the write is refused as not applied before any request, and the text says to pass a file that came from a module or was stored instead.
- A Slack module served by Node cannot read or send a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.
- A Slack lookup setting (`lookup_timeout_ms`, `lookup_retries`, `lookup_failure_cache_ms`) that is not a whole number in range now fails by the setting's name. It was the default, silently. Fix the value or remove the setting.
