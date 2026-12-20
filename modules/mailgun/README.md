# @listen-fire/mailgun

Inbound email through Mailgun as a Listen-Fire module (`@lf/mailgun`). Mail sent to the address you set up at Mailgun, plus a key after a plus sign (`inbox+deals@yourdomain.example`), runs the listens that name that key. Each message has its sender, subject, body and attachments, the same fields `@lf/resend` gives.

## Setting it up

```
listen-fire add @lf/mailgun
listen-fire connect @lf/mailgun --webhook-secret <your HTTP webhook signing key>
listen-fire credential add --module mailgun mail
```

`connect` asks nothing about the two optional settings; each starts at its default: `signature_max_age_seconds` (see What the signature covers below), default 300, and `body_text_characters` (see The text of an HTML email below), default 16,777,216. To change one, connect again with `--yes --setting <name>=<value>`; `--setting <name>=` puts it back to its default.

Receiving needs only the webhook signing key, given to `--webhook-secret`. The credential is for attachments, and both its fields may be left empty when the program reads none:

- `apiKey`: a Mailgun API key. Mailgun keeps each attachment behind its API, and the module fetches it with this key.
- `sendingDomain`: the Mailgun domain the mail is received on. The key is sent only to an attachment stored under this domain.

The module reaches no host of its own named in `lf.reaches`, and may reach any other host over https for an attachment's storage link (see Attachments below). It receives email and does not send it: no node of the module writes.

In Mailgun, add a route that stores the message and forwards it to the address `listen-fire serve` prints for the connection, under `publicUrl` when `lf.yaml` names one.

The module checks each post's signature. It refuses a post signed with another key, and one that carries no message. The signing fields never reach a run or a kept request. The module reads nothing from the process environment.

### What the signature covers

- Mailgun signs a timestamp and a token. It does not sign the message.
- The module checks that signature with the webhook signing key.
- After the signature matches, the module refuses a post whose signed timestamp is more than 300 seconds from this machine's clock, earlier or later. It answers 406 with the post's age and the limit, so Mailgun does not retry. A timestamp that is not a whole number of seconds is refused the same way.
- The limit is the setting `signature_max_age_seconds` (default 300, a whole number of at least 1): `listen-fire connect @lf/mailgun --setting signature_max_age_seconds=3600`. A value that is not a whole number of at least 1 fails the check by name; it is not replaced by the default. Raise it when this machine's clock runs behind. A very large value, such as 9007199254740991, turns the age check off: any signed time is within it. That is the operator's choice.
- A request that `listen-fire` kept and plays again is not checked for age, as it is not checked for its signature.
- The module does not remember the tokens it has seen, and Mailgun signs the timestamp and token, not the email. So anyone who holds one signed post can send it again inside the limit above with another email in it, and the module accepts that as a new email.
- The email's identity, which listen-fire uses to run an email once, is a digest of the email's own content: its Message-Id, sender, recipient, subject, date, plain and HTML bodies, and each attachment's name and size. The same email delivered again, with a new timestamp, token and signature, is one email and starts no second run. A different email is a different run, whatever Message-Id it carries.

## What a movement sees

```
inbox = connect `@lf/mailgun`

function deal(m: <inbox-[:Emails]->>) {
  return "${m.From}: ${m.Subject}"
}

listen to inbox-[e:Emails WHERE e.Key == "deals"]-> fire deal
```

The `Emails` edge, the `Email` record and its `Attachments` are the same as `@lf/resend`'s; the `@lf/resend` README lists them.

## The text of an HTML email

An email that has only an HTML body gets its `Body` from a converter in this module: paragraphs are set apart by a blank line, headings are in capitals, a link is followed by its address in square brackets, and lines wrap at 80 columns. The text is at most `body_text_characters` characters (a whole number from 1 to 67,108,864, default 16,777,216): `listen-fire connect @lf/mailgun --setting body_text_characters=1000000`. When the text is longer, `Body` ends with this line, so a program that reads it can tell:

`[The rest of this message is not shown: it is longer than 1000000 characters. The setting body_text_characters sets this limit.]`

A value that is not a whole number in that range fails the check by name; it is not replaced by the default.

## Attachments

The module is built as a WebAssembly component and declares `files`, so listen-fire lends each call a way to move a file's bytes as a stream. Mailgun's store route lists each attachment in the post's `attachments` field with a link to Mailgun's storage. The module reads that list; a post that carries files inline (a forward route, which posts a multipart form) is refused with a 406 that says so and what to change at Mailgun (a store route), and starts no run. The module does not read inline files, because the kit reads a form only as `application/x-www-form-urlencoded` text.

- **Read a file.** A program reads an attachment's text with `File.read(attachment.File)`, or passes the file on to another system. The module fetches the storage link with the API key (HTTP Basic auth) and hands the response body to listen-fire, which stores it as it arrives. The module never holds the whole file.
- **Where the key goes.** Mailgun serves storage from a host that differs by region, and a package cannot name a pattern of hosts, so the package declares `lf.reachesAnyHost` and listen-fire shows the sentence of why when you add the module. The module sends the key only to an https link on a `mailgun.net` host whose path is `/v3/domains/<sendingDomain>/messages/<key>/attachments/<n>` (a stored attachment of the credential's `sendingDomain`, compared segment by segment), with no user info in it and no port other than 443, and to the origin of a base address you gave with `--base-url`. A link on any other host, or on a Mailgun host with another path, another domain or another port, is refused by name and no request is made. A link on a Mailgun host that is not https fails that file by name, with no request made. The key is used only to fetch stored attachments of the connected domain. A redirect is not followed.
- **A failed download.** A link that answers an error or a redirect fails with the link's host and path. The query part of a link is left out of every text the module writes.
- **File names and types.** A file's name is cut to 1,024 bytes and its type to 255 bytes, and control characters are removed from both, because that is what listen-fire takes of them.
- **An attachment with no file name** is kept and called `attachment-<n>`, where n is its place in the email's list, from 1. One the post lists with no link fails by name when read; the sender's file name is never used as its link. An entry of the list that is not an object is kept in its place the same way, and its read says so. Two attachments of one email can have the same name; each is told apart by its own handle, not by its name.
- **The size.** The module gives listen-fire the length the link states (the length the post listed when the link states none). A file over listen-fire's limit for one stored file (104,857,600 bytes) fails by name; no setting of this module changes that limit.
- **Served by Node.** A module served as a Node process cannot read a file's bytes in this release; built as a component it can.

## Known gaps

`listen-fire modules test` reads collections and makes records, and `@lf/mailgun` has neither: its only edge, `Emails`, is one a program listens to and cannot read. The module test kit does not exercise a module that only listens, so it reports a failure for this module whatever fake it is given. The module is tested by its own tests (`pnpm --filter @listen-fire/mailgun test`) and by a command test in the listen-fire repository.
