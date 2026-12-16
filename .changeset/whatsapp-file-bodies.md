---
"@listen-fire/whatsapp": minor
---

WhatsApp now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a document, image, audio or video that comes on a message with `File.read`, or pass it on, and a reply can send a file from another system or an earlier step, up to listen-fire's limit of 100 MiB for one file.

A download of media Meta delivers by id makes two requests: Meta describes the media, then the module fetches the link Meta gives, both with the access token. The module hands the link's body to listen-fire as it arrives, in pieces, with the size Meta described, and never holds the file. The token goes only to a host the module may reach (`lf.reaches`, and the host of the Graph base URL it was given); a link on any other host is refused by name before any request, and a redirect from the link is refused, since it would carry the token. A Twilio media address is fetched with no credential, and a redirect is followed once with none. Neither the token nor the link appears in a failure's text, its causes or a log line: the text names the media and the link's host. A download cut short fails the step with listen-fire's own text and stores nothing. A 401 names the `@lf/whatsapp` credential to reconnect.

An upload sends the file as one multipart part whose length is known before the first byte. listen-fire stores a file that lives at another system, and the module reads it from the store again for each attempt. A file value with no length is refused as not applied, before anything is sent. An upload that fails keeps its plain error, and the write rule for the message is unchanged: a 4xx is not applied, and any other failed answer, a timeout, a cut connection or an unreadable answer may have been applied.

`lf.reaches` gains `api.twilio.com`. The host Meta serves its media links from is not known from this repository and is not declared: a link on a host that is not `graph.facebook.com` fails by name until its host is added.

### Breaking

- `WhatsappAdapter.resolveFileRef` is now `WhatsappAdapter.download`, and answers `{ source, size, contentType }`. `whatsappModule` still answers `resolveFileRef` to the host.
- `downloadMetaMedia` moved to `media_download` (still exported from the package) and answers `{ source, size, contentType }` where it answered a `Response`. It takes the host's fetch and no longer follows a link on a host the module may not send the token to.
- `WhatsappCloudClient.uploadMedia` takes `{ source, length, filename, mimeType }` where it took `(buffer, filename, mimeType)`, and `sendMediaMessage` takes the same shape where it took `{ buffer, filename, mimeType }`. A source is a function that opens the bytes again for each attempt.
- The `uploadBody` option of `WhatsappCloudClient` and `whatsappNumbers`, and the `UploadBody` type, are gone: the form is built by the kit's multipart helper.
- `WhatsappSources` no longer takes `fetch`, `readFile` or `nodeHandover`; it takes `issuedMedia` and `files`, and its `metaMedia` answers `{ source, size, contentType }`. `NodeFileHandover` is gone, and a handle the module did not issue is refused with `HandleNotIssuedError`.
- `NO_FILE_BYTES_IN_A_COMPONENT`, `nodeFileBytes` and `NodeFileBytes` are gone, with `file_bytes.ts` and `node_stream.ts`. `whatsappSourcesFrom` is gone; `whatsappSourcesWith(ctx, host)` takes a module context that lends file streams and no third argument, and `defineWhatsappModule(host)` takes no second argument.
- `WhatsappCloudClient` and `whatsappNumbers` are no longer replaced by Node versions in `index`.
- A WhatsApp module served by Node cannot read or send a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.
