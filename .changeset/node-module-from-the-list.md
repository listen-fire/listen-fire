---
"@listen-fire/engine": minor
---

`listen-fire add`, `install` and `update` install a module that runs as a Node process from the modules list, with the person's own npm, after a warning and a question. The warning says that listen-fire does not limit what the module does: it can reach any address, read and write any file the user can, and start other programs. `--yes` answers for a script and the warning is still printed. With no terminal and no `--yes`, the command is refused (`NODE_MODULE_NOT_CONSENTED`). `listen-fire modules show` prints what a module is, before install from the list's entry and after from `lf.lock` and the installed folder, and `--packages` lists every package. A role module that runs as a Node process is held to the same answer size as a WebAssembly one. `update` refuses a newer version of the other kind (`UPDATE_KIND_CHANGES`); `add <name>@<version>` takes it.
