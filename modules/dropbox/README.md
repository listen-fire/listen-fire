# @lf/dropbox

Dropbox as a module: browse folders and files, and save files into folders. Dropbox signs in with OAuth 2, so
`listen-fire connect @lf/dropbox` asks for your Dropbox app's client id and secret, and
`listen-fire credential add --module dropbox my_dropbox --credential dropbox` opens the sign in. Install it first with
`listen-fire add @lf/dropbox`. The credential has one optional field, `baseUrl`, the address of the Dropbox API; empty
means Dropbox's own. The module reaches `api.dropboxapi.com` and `content.dropboxapi.com`.

## Folders and files

A folder has `Folders` and `Files`, and the account's root has both. A file has a `Parent` and a `File` you can read.

```
dbx = connect `@lf/dropbox` using my_dropbox

function archive(run: <manual-[:Invocations]->>) {
  write dbx-[:Folders]-> { Name: "Archive" }
}
```

A write that names a folder that already exists in the same place uses that folder.

## Settings

Set it when connecting the module: `listen-fire connect @lf/dropbox --setting folder_pages=100`. It is read on every call. A value that is not a whole number of at least 1 fails the call by the setting's name; it is not replaced by the default.

| setting | default | what it bounds |
|---|---|---|
| `folder_pages` | 50 | the most pages of 2000 entries one read of a folder takes |

A read of a folder returns every entry, or fails naming the folder, the pages it read and this setting. It never returns the pages it had. A folder of 10,000 entries takes 5 requests. A folder search made by a write (to reuse a folder of the same name) is the same read, and fails the write when the parent has more entries than the setting allows.

## Files

The module is built as a WebAssembly component and declares `files`, so listen-fire lends each call a way to move a
file's bytes as a stream.

- **Read a file.** A program reads a Dropbox file's text with `File.read(file)`, or passes the file to another system.
  Dropbox's answer is stored by listen-fire as it arrives, in pieces, and the module never holds the whole file.
- **Create a file from a file.** Give a write along `Files` a `File` that holds a file, from Dropbox or from anywhere
  else, and the module sends it to Dropbox in one request that states its length.

```
write dbx-[:Files]-> { Name: "copied.txt", File: source.File }
```

- **Create a file from text.** `File.from("Written inline", "text")` makes the file to send.
- **A file that Dropbox sends only in part** fails the step, and no file is stored. The text names the file and says
  how many bytes arrived of how many it declared.
- **A 429 from Dropbox** is waited out and the whole file is sent again from its start.
- **A file is at most 100 MiB**, which is listen-fire's limit for one file. Dropbox takes up to 150 MB in a request.
- **Served as a Node process** the module cannot read or create a file from a file argument in this release: the first call that needs them fails with
  `files are served to a module built as a component in this release`.

## Trying it

`pnpm build:component` makes `dist/dropbox.wasm`. `listen-fire modules test .`, run in this folder, runs the programs in
`kit-writes/` against the fake Dropbox: they make a folder, make a file from text, copy a file, and read a file's text.
