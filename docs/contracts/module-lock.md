# The module lock file and the installed folder

Version: 1

A project can pin the modules it runs against. `listen-fire add` fetches a module from a container registry into the project's `lf-modules/` folder and records what it fetched in `lf.lock`. The lock file says which module, which version and which bytes. The folder holds them. A host reads both with no network.

- **The version is an integer**, stated at the top of this document and held by `MODULE_LOCK_VERSION`. It is written as `lockVersion` in `lf.lock`.
- **Refusal:** a reader handed another `lockVersion` refuses the lock file by name. It never reads it as though it were version 1.
- **Who reads this:** `listen-fire` (every command that starts a module), the Node loader, and any other host that runs a project's installed modules.
- **What is not here:** how a module is built or published, and how a host starts a module. The module's protocol is [adapter-protocol.md](adapter-protocol.md).

## The module manifest

Every module has a manifest. It is JSON. It is held in the registry entry (below) and copied into the installed folder as `lf-module.json`.

```ts
interface ModuleManifest {
  name: string;            // "@lf/airtable": see Names
  version: string;         // "0.14.0"
  protocol?: number;       // the adapter protocol's integer version; required for runs "component" and "remote"
  protocolMinor?: number;  // absent reads as 0
  runs: 'component' | 'remote' | 'mcp';
  reaches: string[];       // host names the module may send requests to
  // runs "remote" adds:
  url?: string;
  auth?: unknown;
  // runs "mcp" adds:
  oauth?: unknown;         // and url
}
```

- **`protocolMinor`** is the minor of the protocol the module needs its host to speak. Absent reads as 0. The rule is the protocol's own ([Versioning](adapter-protocol.md#versioning)).
- **The three kinds:**
  - `component` is a WebAssembly module that runs inside the host. It has a file, `module.wasm`.
  - `remote` is a module served at a `url`. It has no file.
  - `mcp` is an MCP server at a `url`. It has no file.
- **`reaches`** lists the host names the module may send requests to. It does not list addresses a person gives the module when they connect it. Each entry is a plain host name; a reader refuses a manifest with anything else in it.
- **A reader ignores fields it does not know.**
- **A host refuses a `runs` it does not know, by name.**
- **An installer refuses a module before fetching its file** when the module's `protocol` is not one it speaks, or its `protocolMinor` is above the minor it speaks.

## A registry entry

A module version is one entry in a container registry. The entry follows the WebAssembly convention for container registries, so other WebAssembly tools can read it.

- **The entry** is an image manifest, media type `application/vnd.oci.image.manifest.v1+json`.
- **A component's entry:**
  - Its config has media type `application/vnd.wasm.config.v0+json`.
  - It has one layer, media type `application/wasm`. The layer is the `module.wasm` file.
  - A reader rejects an entry with more than one layer.
- **The module manifest** is the entry's annotation `io.github.listen-fire.module`, as JSON text. It is not a second layer.
- **The entry's digest** is the SHA-256 of the image manifest. It covers the annotation, so it covers the module manifest.
- **The module's checksum** is the digest of its `application/wasm` layer.
- **A `remote` or `mcp` entry** has `artifactType` `application/vnd.listen-fire.module.v1+json`, the empty config (`application/vnd.oci.empty.v1+json`) and the empty layer. It carries the same annotation. It has no `application/wasm` layer, so it has no checksum.

## Names

- **A module's name is `@scope/name`.** Each of the scope and the name uses lower case letters, digits, `-`, `_` and `.`, and starts and ends with a letter or a digit.
- **`@lf/<name>` maps to the address `ghcr.io/listen-fire/modules/<name>`, by rule.** No list of modules is held anywhere to do it.
- **The lock file records the address actually used**, so nothing maps a name again after the module is added.
- **`LF_REGISTRY_BASE` replaces `ghcr.io/listen-fire/modules` in that rule,** for a mirror. A project that uses one sets it wherever `add`, `install` or `update` runs; unset, the address is `ghcr.io/listen-fire/modules`.
- **An `@lf/` name comes only from where `@lf/` maps.** An installer refuses a lock entry whose name is under `@lf/` and whose `source` is any other address (`MODULE_NAME_RESERVED`), before any request.

## The lock file

`lf.lock` sits beside `lf.yaml`. It is JSON.

```ts
interface ModuleLock {
  lockVersion: 1;
  modules: { [name: string]: LockedModule };
}

interface LockedModule {
  checksum?: string;       // "sha256:<hex of module.wasm>"; absent for a kind with no file
  digest: string;          // "sha256:<hex of the image manifest>"
  manifest: ModuleManifest; // the annotation's JSON as the registry holds it
  range: string;           // never empty; what an update stays within
  source: string;          // the registry address the module was fetched from
  version: string;         // the exact version
}
```

```json
{
  "lockVersion": 1,
  "modules": {
    "@lf/airtable": {
      "checksum": "sha256:<hex of the .wasm>",
      "digest": "sha256:<hex of the image manifest>",
      "manifest": {
        "name": "@lf/airtable",
        "protocol": 2,
        "protocolMinor": 0,
        "reaches": ["api.airtable.com"],
        "runs": "component",
        "version": "0.14.0"
      },
      "range": "0.14",
      "source": "ghcr.io/listen-fire/modules/airtable",
      "version": "0.14.0"
    }
  }
}
```

- **The form:** keys sorted at every level, two space indent, a final newline. A file that differs only by `\r\n` line endings is in this form.
- **A field a reader does not know is refused, never dropped.** At the top level or in a module's entry, a reader refuses the lock file by naming the field (`LOCK_FIELD_UNKNOWN`): a rewrite would otherwise lose it. So any new field there ships with a new `lockVersion`.
- **Fields inside `manifest` are kept whole.** A reader ignores those it does not know, and a rewrite keeps them.
- **`digest`** lets an install fetch exactly what was locked, even if a tag has since moved.
- **`manifest`** is the annotation as the registry holds it. A module that states no `protocolMinor` has none here either.
- **`range`** is always a non-empty string. It is what an update stays within. The rules below say how a range is read, and what the lock records when `add` is given none.
  - Giving `add` no range means it picks the newest release. That is about the command's argument only. The lock never records an empty range.
  - `0.14` means the newest `0.14.x`.
  - `1` means the newest `1.x.y`.
  - `0.14.2` means exactly that version.
  - Tags that are not versions are ignored.
  - A prerelease is taken only when named exactly.
  - When `add` is given no range, the lock records the picked version's compatibility key: `0.14` under 0.x, `1` from 1.0. So an update never crosses a breaking change.
- **A write is atomic.** The lock is written to `lf.lock.partial` beside it and renamed into place. A reader reads only `lf.lock`. A `lf.lock.partial` left by an interrupted write is replaced by the next write.

## The installed folder

```text
lf-modules/
  @lf/
    airtable/
      lf-module.json     the annotation's text, byte for byte
      module.wasm        a component only
```

- **A module's folder** is `lf-modules/<scope>/<name>/`, as `node_modules` scopes packages.
- **A folder without `lf-module.json` is not installed.** It is the same as a missing one.
- **A `.partial-*` folder is never an installed module.** The installer writes a module beside its final place as `lf-modules/.partial-<random>/` and renames it into place. A reader ignores every `.partial-*` folder.
- **A link is never followed.** `lf-modules`, a scope folder, a module's folder and its files are each real, or absent. A reader and a writer refuse a link at any of them by name (`MODULE_FOLDER_LINKED`), and touch nothing through it. `check` reports one.
- **`add`, `install` (not `--frozen`) and `update` list `lf-modules/` in the project's `.gitignore` when they write a module's folder.** `install --frozen` changes neither `lf.lock` nor `.gitignore`. It does write `lf-modules/`.
- **A command writes a module's folder first and `lf.lock` second.** An interrupted command can leave a folder the lock does not name, or an older lock entry. `listen-fire install` repairs both.
- **Text from a registry is escaped before a command prints it.**

## How a host verifies, with no network

For each module the lock names, a host checks:

1. The folder exists and holds `lf-module.json`.
2. `lf-module.json` parses to the lock's `manifest`.
3. For a component, the SHA-256 of `module.wasm` is the lock's `checksum`.

Any difference refuses that module, by name. A host reaches no registry to do this.

A module's allowed hosts are its manifest's `reaches`, plus whatever the host's own user configuration adds, as for a bundled component.

## Changes

- **Version 1:** first version (0.16.x, the release that ships `listen-fire add`).
