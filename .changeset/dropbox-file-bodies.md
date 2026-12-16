---
"@listen-fire/dropbox": patch
---

Dropbox now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a Dropbox file, pass it on, and create a Dropbox file from a file, up to listen-fire's limit of 100 MiB for one file.

A download hands Dropbox's answer to listen-fire as it arrives, in pieces, together with the length Dropbox states. The module never holds the file, and the answer to `resolveFileRef` is "stored as this file". A download that Dropbox cuts short fails the step with listen-fire's own text (`the file "x.bin" was declared to be 20971520 bytes, but 5242880 arrived`) and stores nothing. Before, the module turned the download into a Node stream, which a component cannot do, and refused to move file bytes as a component.

An upload sends the file in one request that states its length. A file listen-fire stores is read from the store; a file that still lives at Dropbox is read from the link listen-fire puts on it, once for each send. After a 429 the whole file is sent again from its start. A file value that carries no length is refused as not applied, before anything is sent. The write rule is unchanged: a 4xx is not applied, and any other failed answer, a timeout, a cut connection or an unreadable answer may have been applied.

`node_stream.ts` is gone. Served as a Node process the module can no longer move file bytes: the first use fails with `files are served to a module built as a component in this release`. The client's `uploadStream` takes a body and its length; `uploadBytes` stays for text.
