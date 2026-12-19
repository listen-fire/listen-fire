# @lf/whatsapp

WhatsApp (the Meta Cloud API) as a module: the messages a number receives, the replies, reactions and typing it sends,
and the documents, images, audio and video that come on a message. `listen-fire connect @lf/whatsapp` takes the Meta
access token and the number's id. WhatsApp through Twilio is not read: a credential with a Twilio account in it is
refused by name.

## Files

The module is built as a WebAssembly component and declares `files`, so listen-fire lends each call a way to move a
file's bytes as a stream.

- **Read a file.** A message's `Attachments` hold the media it carries. A program reads one's text with
  `File.read(attachment.File)`, or passes the file on to another system. The module asks Meta to describe the media by
  its id, then fetches the link Meta gives. listen-fire stores the answer as it arrives, in pieces, and the module never
  holds the whole file.
- **The access token.** The module sends the token to Meta's Graph API and to the link, and only to a host named in
  `lf.reaches` or the host of the Graph base URL it was given. A link on any other host is refused by name before any
  request is made, and a redirect from the link is not followed. The token and the link are left out of every error, log
  line and answer the module makes; the host stays in them.
- **Media host.** Which host Meta serves its media links from is not written anywhere in this repository, so
  `lf.reaches` names only `graph.facebook.com`. A link on another host fails by name until its host
  is added there.
- **Exposed media.** A media address the host exposed is fetched with no credential. A redirect is followed once, with
  no credential.
- **The size.** The module gives listen-fire the size Meta describes for the media. A download that ends at another
  length fails to store, and listen-fire says the file's name and both lengths.
- **Sending a file.** A reply with a `File` uploads it to the number's media store as one multipart part, then sends the
  message by the media id Meta answers. The file's length goes in the form before its first byte, so a file value with no
  length is refused as not applied, before anything is sent. The file is read from listen-fire's store again for each
  attempt. An upload that fails leaves a plain error and sends no message; a send that Meta may have received is not sent
  again.
- **Served by Node.** A WhatsApp module served as a Node process cannot read or send a file's bytes in this release;
  built as a component it can.
