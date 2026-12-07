# Movement files in Zed

You can write `.mvt` programs in Zed with highlighting, and with errors, completion, hover, go to definition and fixes as you type. The Zed extension is in [`editors/zed`](../editors/zed). Its highlighting comes from the grammar in [`editors/tree-sitter-movement`](../editors/tree-sitter-movement), and everything else comes from `listen-fire lsp`, the language server built into `listen-fire`.

1. Install Rust through rustup, which Zed needs to build the extension. Zed adds the `wasm32-wasip2` target itself.
2. In Zed, run `zed: install dev extension` and pick `editors/zed` in your clone of this repository.
3. Open your project folder, the one with `lf.yaml`, and trust it when Zed asks. Zed starts no language server in a folder you haven't trusted.
4. If `listen-fire` is not on your PATH, tell Zed where it is in Zed's `settings.json`:

```json
"lsp": {
  "listen-fire": {
    "binary": {
      "path": "/path/to/listen-fire/target/release/listen-fire",
      "arguments": ["lsp"],
      "env": { "PATH": "/path/to/node-22/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin" }
    }
  }
}
```

- With a `path`, Zed runs that binary with exactly the `arguments` you give, so `["lsp"]` must be there. Without a `path`, the extension finds `listen-fire` on your PATH and adds `lsp` itself.
- The language server runs with your login shell's PATH, and each `env` entry replaces the shell's own.
- A project with custom plugins needs Node 24.20 or later. If an older `node` comes first on that PATH, the plugins don't start, and every call to one shows as an unknown import. Set `env.PATH` as above, or make Node 24 your shell's default (`nvm alias default 24`).

## Changing the grammar

Zed fetches the grammar at the commit that `rev` names in [`extension.toml`](../editors/zed/extension.toml).

1. Run `editors/tree-sitter-movement/check.sh`. It needs the tree-sitter CLI, and fails unless every `.mvt` file in the repository parses with no error node.
2. Commit the grammar.
3. Move `rev` to that commit.

Until that commit is pushed, set the grammar's `repository` to `file:///path/to/your/clone` to rebuild it locally.
