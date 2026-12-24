# The module lock file and the installed folder

Version: 2

A project can pin the modules it runs against. `listen-fire add` fetches a module from a container registry into the project's `lf-modules/` folder and records what it fetched in `lf.lock`. The lock file says which module, which version and which bytes. The folder holds them. A host reads both with no network.

- **The version is an integer**, stated at the top of this document and held by `MODULE_LOCK_VERSION`. It is written as `lockVersion` in `lf.lock`.
- **A reader reads formats 1 and 2. A writer writes format 2.** A format 1 lock holds no module that fills a role (see Names).
- **Refusal:** a reader handed any other `lockVersion` refuses the lock file by name (`LOCK_FORMAT_UNKNOWN`: it reads formats 1 and 2). It never reads it as though it were format 1 or 2.
- **Who reads this:** `listen-fire` (every command that starts a module, and `check`) and `@listen-fire/embed` (`loadInstalledModules`, which answers a plugin module as `{ plugin, package }` beside an adapter module's `{ module, package }`). A reader handed the `lf-modules` folder reads `lf.lock` from the folder's parent. Any other host that runs a project's installed modules follows this document.
- **What is not here:** how a module is built, and how a host starts a module. The module's protocol is [adapter-protocol.md](adapter-protocol.md). What `listen-fire modules publish` writes is under [A registry entry](#a-registry-entry).

## The module manifest

Every module has a manifest. It is JSON. It is held in the registry entry (below) and copied into the installed folder as `lf-module.json`.

```ts
interface ModuleManifest {
  name: string;            // "@lf/airtable": see Names
  role?: string;           // "limiter": the role the module fills; absent for an adapter or a plugin
  version: string;         // "0.14.0"
  protocol?: number;       // the adapter protocol's integer version; required for runs "component" and "remote"
  protocolMinor?: number;  // absent reads as 0
  runs: 'component' | 'remote' | 'mcp';
  reaches?: string[];      // host names the module may send requests to; runs "component" and "remote" only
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
- **`reaches`** lists the host names the module may send requests to. It does not list addresses a person gives the module when they connect it.
  - A reader reads it for `component` and `remote` modules. It ignores a `reaches` in an `mcp` manifest.
  - It is optional. Absent reads as an empty list.
  - Each entry is a lower case host name: the letters `a` to `z`, digits, `-` and `.`. Each label between dots is 1 to 63 characters and neither starts nor ends with `-`. The whole name is at most 253 characters.
  - A reader refuses a manifest whose `reaches` is not a list of such names.
- **`reachesAnyHost`** is one sentence, in the module's words, of why it cannot name every host it reaches. It is optional. A vendor that hands out links on hosts it does not document is the case it is for.
  - It is text of 1 to 300 characters, counted as Unicode code points, and not only white space (the characters Rust or JavaScript trims, and the next-line mark and byte order mark). A reader refuses any other value, `true`, `false` and `null` included, and the manifest is unreadable.
  - When it is present, the host lets the module's requests go to any host, over https on port 443 only. Plain http and other ports stay refused for a host the module does not name, and no redirect is followed (`listen-fire` sends the request so; the Node host holds it only when the embedder's `ctx.fetch` honours `redirect: 'manual'`, and refuses the request by name when it followed one). The host does not check the address a name resolves to, for a named host or any other.
  - `reaches` still lists the hosts the module can name, and an empty `reaches` without this field means no host.
  - It is compared with the registry's manifest like every other field. `add`, `update`, `lf.lock` and `listen-fire modules` show the sentence.
- **`capabilities`** lists what a module is lent beyond the ordinary: `state` ([module-state.md](module-state.md)), `connect` ([lent-connection.md](lent-connection.md)) and `models` ([a judge asks the models role](role-modules.md#a-judge-asks-the-models-role)). It is optional, and written only when the list is not empty. listen-fire refuses a name it does not lend. A module that declares `connect` and fills no role, or `models` and fills any role but the judge (an adapter or a plugin may declare it), is refused (`MODULE_CAPABILITY_NOT_LENT`), and the package and the file must agree (`MODULE_CAPABILITIES_MISMATCH`).
- **`role`** is one of `models`, `judge`, `store`, `files`, `limiter`, `browser`, `wake`, `ocr`, `secrets` or `movements`. A module that fills a role has `name` as its plain name, and is written `role=name` ([Names](#names)).
  - A reader refuses a `role` that is not text, and a word that is not a role: `the manifest's "role" is "x", which is not a role (models, judge, store, files, limiter, browser, wake, ocr, secrets, movements)`.
  - A module that fills a role offers that role's contract, not the adapter contract. `add` and `modules publish` refuse a module whose manifest names a role while its file offers the adapter contract (`MODULE_CONTRACT_MISMATCH`).
  - This release runs and publishes a module that fills the limiter, models, judge, ocr or files role. It can add and store a module that fills any other role, and refuses to run or publish it. [A module that fills a role](role-modules.md) has the rest. What each part does with a module that fills the limiter role:
    - `add` stores the module and ends with `next: listen-fire connect limiter=@lf/postgres`, with the module's own written name. A module that declares `connect` adds the line `It may open connections, only to addresses you give it in its settings.` before it.
    - `add` of any component that declares `models` (an adapter, a plugin or a judge) prints the line `It may ask your models role for answers; each call is charged to the run.` before it stores the module. `modules show` of an added adapter or plugin that declares it prints the line too.
    - `add` of a component prints one line for each capability its manifest declares, after the line on its address and in the order `state`, `connect`, `models`, `files`: `It may keep data of its own between calls (module state).`, the line on connections above, the line on models above, and `It may read the files a step hands it, and store files it fetches.`
    - `connect` asks the module's settings, writes its entry in the secrets file and opens the module once. It fetches nothing: a module that is not added answers `{written} is not installed here: listen-fire add {written}`.
    - `modules show <written name>` prints the lock's facts, `fills the limiter role`, the settings that give an address, the settings and whether `connect` has set it up. It never prints a setting's value.
    - `modules publish` publishes it, with `It fills the limiter role.` in the preview, and `It may open connections, only to addresses its operator gives in its settings.` when it declares `connect`.
    - `credential add --module` refuses it: `{written} fills the limiter role and takes no user credential: listen-fire connect {written} sets it up`.
    - `modules test` tests it by its folder ([a module that fills a role](adapter-protocol.md#a-module-that-fills-a-role)); by name it is told to give the folder.
    - A project whose `lf.yaml` names it under `core:` runs it as the limiter. The key gives the role, so `lf.yaml` holds the plain name: `core: { limiter: "@lf/postgres" }`. A value that writes the role (`core: { limiter: "limiter=@lf/postgres" }`) is refused: `lf.yaml: core.limiter: write "@lf/postgres": the key gives the role. (MODULE_NAME_INVALID)`.
    - A module that fills any other role: `add` stores it and its last line is `{written} fills the {role} role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles.`, with no code and exit 0. `modules show` prints the same sentence. `connect`, `credential add --module`, `modules test` and `modules publish` refuse it, and a project that names it under `core:` fails to load, with that sentence and `(MODULE_ROLE_NOT_SUPPORTED)`.
    - `loadInstalledModules` in `@listen-fire/embed` runs the module its `roles` option names for the models, judge, files or ocr role, as `listen-fire` runs the one `core:` names. An installed role module that no role names is not started (its file is still checked against the lock, as every entry is), and naming another role is refused with its own sentence and `(MODULE_ROLE_NOT_SUPPORTED)`.
    - A module that fills a role and is named nowhere in `lf.yaml` stops nothing. `run` and `check` do not use it.
- **A reader refuses a manifest** whose `name` is not a module name (see Names), whose `role` is not a role, whose `version` is not text, whose `protocol` or `protocolMinor` is not a whole number, whose `protocol` is absent for `component` or `remote`, or whose `url` is absent or not text for `remote` or `mcp`.
- **A reader ignores fields it does not know,** except that their numbers must be whole numbers (Numbers, below).
- **Numbers:** every number in `lf.lock` and in a module manifest is a whole number, whether or not the field is known. It is digits only, with no sign, no fraction and no exponent, no leading zero except `0` itself, and at most 18446744073709551615. A field that needs a fraction is written as text. This binds every future manifest field.
  - The rules for the text itself come before these (The text must be JSON this contract reads, below).
  - A lock that holds any other number is refused. The order of the reader's checks, under The lock file, gives the code for each place.
  - An `lf-module.json` that holds one is `MODULE_MANIFEST_MISMATCH`, because it cannot match the lock.
  - `add`, `install` and `update` refuse the module manifest a registry entry carries (the annotation `io.github.listen-fire.module`) when it holds one (`MODULE_ENTRY_UNREADABLE`), before fetching the file. The rule does not reach the numbers of the image manifest around it, such as its `size` fields.
- **A host refuses a `runs` it does not know, by name.** Inside a lock entry, a `runs` a reader does not know makes the lock `LOCK_UNREADABLE`.
- **An installer refuses a module before fetching its file** when the module's `protocol` is not one it speaks, or its `protocolMinor` is above the minor it speaks. `add` and `update` do so after reading the registry entry. `install` does so for every entry of the lock before it makes any request.

## A registry entry

A module version is one entry in a container registry. The entry follows the WebAssembly convention for container registries, so other WebAssembly tools can read it.

- **The entry** is an image manifest, media type `application/vnd.oci.image.manifest.v1+json`.
- **A component's entry:**
  - Its config has media type `application/vnd.wasm.config.v0+json`.
  - It has exactly one layer, media type `application/wasm`, with a `sha256:` digest. The layer is the `module.wasm` file.
  - A reader rejects an entry with any other number of layers, and one whose module manifest does not say `runs: component`.
- **The module manifest** is the entry's annotation `io.github.listen-fire.module`, as JSON text. It is not a second layer.
- **The entry's digest** is the SHA-256 of the image manifest. It covers the annotation, so it covers the module manifest.
- **The module's checksum** is the digest of its `application/wasm` layer.
- **A `remote` or `mcp` entry** has `artifactType` `application/vnd.listen-fire.module.v1+json` and the empty config (`application/vnd.oci.empty.v1+json`). It carries the same annotation. It has no `application/wasm` layer, so it has no checksum.
  - A reader accepts no layer, or one layer whose media type is the empty one (`application/vnd.oci.empty.v1+json`). It rejects any other layers.
  - A reader rejects one whose module manifest says `runs: component`.
- **A reader rejects an image index**, a manifest whose `mediaType` is present and is not the image manifest type, and an entry whose config is neither of the two above.
- **The entry's `layers` may be absent.** It then reads as no layers.

### What a writer writes

A writer is a program that puts a module in a registry, as `listen-fire modules publish` does. It writes a component's entry as follows. Another writer that does the same makes an entry `add` reads.

- **The tag is the module's `version`.** It is a semantic version with no build part (nothing after `+`). It is also a registry tag. A tag has at most 128 characters. Each is a letter, a digit, `_`, `.` or `-`. The first is a letter, a digit or `_`.
- **The config blob** is the text `{"architecture":"wasm","layerDigests":["sha256:<hex of the layer>"],"os":"wasip2"}`. The image manifest's `config` names its digest, its size and the media type above.
- **The image manifest** has `schemaVersion` 2, `mediaType` `application/vnd.oci.image.manifest.v1+json`, the `config`, one layer (`application/wasm`, with its digest and size) and the annotations.
- **The module manifest** is the annotation `io.github.listen-fire.module`. It holds `name`, `protocol`, `protocolMinor`, `reaches`, `runs` (`component`) and `version`. A writer always writes `protocolMinor`, 0 included, and `reaches`, an empty list included.
- **The source annotation** is `org.opencontainers.image.source`. A writer writes it only when the package's `repository` is an `https` address with a host and with no user name, password, query or fragment. It drops one trailing `.git`. Publish refuses an `https` address that holds a user name or password (`PUBLISH_REPOSITORY_INVALID`), because the annotation is public. Any other address writes no annotation.
- **Every JSON text a writer sends** (the config blob, the image manifest, the module manifest) has its keys sorted at every level and no spaces. It holds no time stamp, so the same module file and the same package make the same bytes.

A reader does not require the sorted keys or the missing spaces: it reads keys in any order and with spaces. It ignores what it does not know, which includes the source annotation. It still applies every rule that [The lock file](#the-lock-file) lists under "The text must be JSON this contract reads", and the rule that numbers must be whole. It never reads the config blob's content. What a reader requires is the list under A registry entry, above.

## Names

- **A module is written `[role=]@scope/name`.**
  - The scope and the name are each one or more of the letters `a` to `z`, the digits `0` to `9`, `-`, `_` and `.`, and start and end with a letter or a digit.
  - The role is one of the ten words `models`, `judge`, `store`, `files`, `limiter`, `browser`, `wake`, `ocr`, `secrets` and `movements`, in lower case.
  - A name with no role is an adapter or a plugin: `@lf/airtable`. A name with a role is a module that fills that role: `limiter=@acme/postgres`.
  - A role is read only from the text before the `=`, or from a manifest's `role`. No name implies one.
  - A command also takes a range after the name, from the first `@` after the `/`: `limiter=@acme/postgres@1.2`.
- **The written form is the module's name everywhere.** It is the key in `lf.lock`, the module's folder, the argument of `add`, `remove` and `update`, and the name in a modules list entry. The manifest holds `name` and `role` apart, and the two joined are the written form.
- **The scope `@builtin` is kept for the parts built into listen-fire.** A reader refuses a lock key or a manifest under `@builtin/`. A command refuses to add, install or publish one, and `add` refuses a registry entry whose manifest names one (`MODULE_NAME_RESERVED`): `store=@builtin/sqlite is under @builtin/, which is kept for the parts built into listen-fire. A module that is published, added or installed takes another scope.` Only the scope `builtin` is kept: `@builtinx/y` is an ordinary name.
- **A name is not special because of its scope.** A name starting `@lf/` grants nothing. A module added by its address may call itself any name except one under `@builtin/`; the output says it is not from the modules list.
- **A name is found in the modules list.** `add @scope/name` and `add role=@scope/name` read the module's entry in [the modules list](modules-list.md), which says the registry address to fetch from. No name maps to an address by a rule of its own.
- **The lock file records the address actually used**, so nothing looks a name up again after the module is added. `install`, `check` and `run` never read the list.
- **A registry address is `<registry>/<repository>`.**
  - The registry is a lower case DNS name or an IPv4 address, or exactly `[::1]`, each with an optional `:<port>`. It holds a dot or a port, or is `localhost` or `[::1]`.
  - A DNS name is labels joined by `.`. A label is one or more of the letters `a` to `z`, the digits and `-`, and neither starts nor ends with `-`. A label may not be empty, so a name that is empty, starts or ends with `.`, or holds `..` is refused. Upper case letters, `_` and every other character are refused. An IPv4 address is read as a name of digit labels.
  - A port is one or more digits, with no upper limit. A `:` with no digits after it is refused.
  - The registry's labels have no length limit, and the whole name has none either.
  - The repository is one or more parts joined by `/`. Each part is the letters `a` to `z`, the digits `0` to `9`, `.`, `_` and `-`, and starts and ends with a letter or a digit.
  - A registry is spoken to over plain HTTP only when it is `localhost`, `127.0.0.1` or `[::1]`. Every other registry is spoken to over HTTPS.
- **A name asked for is the name the module gives itself.** `add` of a name refuses a module whose manifest gives another name or another role (`MODULE_NAME_MISMATCH`).
- **A module already pinned is never replaced by one of the same written name from another source.** `add` refuses it (`MODULE_SOURCE_DIFFERS`), and says to run `remove` first. `install` and `update` fetch only from the entry's own source.
- **A module added by name is not replaced by adding its address.** `add <address>` refuses a module whose lock entry has `listed: true` from that address (`MODULE_ADDED_BY_NAME`), and says to run `remove` first.

## The lock file

`lf.lock` sits beside `lf.yaml`. It is JSON.

```ts
interface ModuleLock {
  lockVersion: 1 | 2;      // a writer writes 2
  modules: { [written: string]: LockedModule };  // keyed by the written name (see Names)
}

type LockedModule = RegistryEntry | NodeEntry;

interface RegistryEntry {
  checksum?: string;       // "sha256:<hex of module.wasm>"; absent for a kind with no file
  digest: string;          // "sha256:<hex of the image manifest>"
  listed?: boolean;        // true: added by name through the modules list; written only when true
  manifest: ModuleManifest; // the annotation's JSON as the registry holds it
  range: string;           // never empty; what an update stays within
  source: string;          // the registry address the module was fetched from
  version: string;         // the exact version
}

// A module that runs as a Node process, installed with npm (see A Node module, below).
interface NodeEntry {
  listed: true;            // a Node module is added only through the modules list
  node: {
    engines: string;       // the Node versions it runs on, as its package's engines.node: ">=24.20.0"
    integrity: string;     // npm's checksum of the package's file: "sha512-<base64 of 64 bytes>"
    package: string;       // the npm package name: "@listen-fire/document-ai"
    start: string;         // the install entry in the package the host starts: "lf-external.yaml"
  };
  range: string;
  version: string;         // the exact version of the npm package
}
```

```json
{
  "lockVersion": 2,
  "modules": {
    "@lf/airtable": {
      "checksum": "sha256:<hex of the .wasm>",
      "digest": "sha256:<hex of the image manifest>",
      "listed": true,
      "manifest": {
        "name": "@lf/airtable",
        "protocol": 2,
        "protocolMinor": 0,
        "reaches": [
          "api.airtable.com"
        ],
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

- **A lock entry is valid only when:**
  - its key is a written module name (see Names), and holds a role only in format 2;
  - its `version` is a semantic version (semver.org 2.0.0), and its `source` is a registry address;
  - its `digest`, and its `checksum` when present, are `sha256:` followed by 64 lower case hex characters;
  - its `listed`, when present, is `true` or `false`;
  - its `range` is a range (below) that contains `version`;
  - its `manifest` is a module manifest whose `name` and `role`, joined as the written form, are the entry's key, and whose `version` is the entry's `version`;
  - it has a `checksum` when its manifest says `runs: component`.
- **A Node entry is valid only when** its key and its `version` and `range` are as above, `listed` is `true`, and `node` is an object of exactly the four fields: `package` an npm package name (lower case, an optional scope, starting with a letter or a digit), `start` a file name ending `.yaml` with no `/`, `integrity` `sha512-` and the base64 of 64 bytes as npm writes it, and `engines` a Node version range as npm reads it (`>=24.20.0 <25`, `^24.20.0`, `24.x`, `24`, `v24`, `>= 24`, `*`), comparators joined by spaces, alternatives by `||`. A range that is none of those, such as `banana`, is refused by name. An entry that holds `node` and any of `source`, `digest`, `checksum` or `manifest` is refused (`LOCK_UNREADABLE`). A field inside `node` the reader does not know is `LOCK_FIELD_UNKNOWN`, naming `modules.<name>.node.<field>`.
- **A reader refuses a lock file that is not valid,** by naming the entry and the field (`LOCK_UNREADABLE`). That covers a file that cannot be read, is not JSON, or is not an object. Every command that reads the lock checks every entry, so `check` and `install` agree on what a valid lock is. A lock entry for a module that `runs: remote` or `runs: mcp` is valid. A command that would use it refuses it with `MODULE_KIND_NOT_INSTALLABLE`.
- **The order of the reader's checks** is: the bytes are text that is JSON this contract reads (below), and an object (`LOCK_UNREADABLE`); `lockVersion` is a whole number (`LOCK_UNREADABLE`; one above 18446744073709551615 is not whole); `lockVersion` is 1 or 2 (`LOCK_FORMAT_UNKNOWN`); only then every other rule. A later format may allow what these refuse, so nothing but `lockVersion` is judged before the format is known. A lock with `lockVersion` 3 and a number that is not whole elsewhere is `LOCK_FORMAT_UNKNOWN`.
  - After the format is known: no top level field is unknown (`LOCK_FIELD_UNKNOWN`); `modules` is an object; then each entry in turn. The first refusal is the answer, and it refuses the whole lock.
  - Fields and entries are checked in byte order of their names' UTF-8 text, whatever order the file holds them in. The first unknown field named is the first in that order. Entries are taken in that order too.
  - An entry is checked in this order:
    1. Its key is a written module name. In format 1, a key that holds a role is refused: `"{key}" fills a role, which lock format 1 cannot hold`. A key under `@builtin/` is refused.
    2. It is an object.
    3. None of its fields is unknown (`LOCK_FIELD_UNKNOWN`, naming `modules.<name>.<field>`).
    4. `version`, then, for an entry that holds `node`: none of the registry fields, then `node` (its unknown fields, `package`, `start`, `integrity`, `engines`), then `listed` and `range`, then that `listed` is `true`; the steps below do not apply to it. For any other entry: `source`, then `digest`, then `checksum`, then `listed`.
    5. `range`, including that it holds `version`.
    6. `manifest`, in the order below.
    7. A component has a `checksum`.
  - Each of these is `LOCK_UNREADABLE` unless named. A field that is absent or of the wrong type is refused at its place in these orders.
  - `manifest` is checked in this order:
    1. It is an object.
    2. No number anywhere inside it is other than whole, in a field the reader knows or not.
    3. `name` is text, and a plain module name (no role in it). A name under `@builtin/` is refused.
    4. `role`, when present, is text and one of the ten roles.
    5. `version` is text.
    6. `protocol`, when present, is a whole number.
    7. `protocolMinor`, when present, is a whole number.
    8. `runs` is text, and one of the three kinds.
    9. `url`, for `remote` and `mcp`, is present and text.
    10. `reaches`, for `component` and `remote`, is a list of host names, and `reachesAnyHost`, when present, is text of 1 to 300 characters that is not only white space.
    11. `protocol` is present, for `component` and `remote`.
    12. `name` and `role` joined as the written form are the entry's key (a key with a role needs a manifest `role`, and a manifest `role` needs a key with it), then `version` is the entry's `version`.
  - A number that is not whole is refused in an unknown top level field or an unknown field of an entry as that unknown field (`LOCK_FIELD_UNKNOWN`), because the field itself is refused.
  - So `"x": 2.5` at the top level is `LOCK_FIELD_UNKNOWN`. In an entry it is `LOCK_FIELD_UNKNOWN`. As `manifest.x` it is `LOCK_UNREADABLE`. As `manifest.protocolMinor` it is `LOCK_UNREADABLE`.
- **The text must be JSON this contract reads.** This is judged on the whole text, every part of it, before anything else. Each of these five faults refuses it:
  - bytes that are not valid UTF-8;
  - a byte order mark;
  - nesting more than 127 levels deep, counting each array and object, the outermost as level 1;
  - a `\u` escape that is a surrogate without its pair, in any string or key (a surrogate pair written as two escapes is one legal character);
  - a number too large to hold as a 64 bit float, such as `1e400`.
- **Where the refusal lands.**
  - A value that a repeated key later replaces is still part of the text. A fault inside it still refuses the file.
  - For `lf.lock` the refusal is `LOCK_UNREADABLE`, at the first step, before `lockVersion` is looked at. So `"zz": 1e400` beside `lockVersion` 2 is `LOCK_UNREADABLE`.
  - For `lf-module.json` the refusal is `MODULE_MANIFEST_MISMATCH`.
- **Every other rule is about the values that count.** When a key appears twice in one object, the last one counts, and only it is judged: `"zq": 2.5, "zq": 1` holds the whole number 1. A number that is not too large, such as `1e-400` (which a 64 bit float holds as 0), is judged by the rules for numbers: it is not whole.
- **`lf.lock` is never read through a link, and only as a regular file** (A link is never followed, under The installed folder).
- **The written form** is this, byte for byte, with `lockVersion` 2. Another writer that produces these bytes is accepted by `install --frozen`.
  - Keys are sorted at every level, inside `manifest` too, in byte order of their UTF-8 text. An array keeps its order.
  - Each member and each array element is on its own line, indented two spaces for each level of depth. There is one space after a `:`, none before it. There is no trailing space and no tab.
  - An empty object is `{}` and an empty array is `[]`.
  - A string is in double quotes. `"` and `\` are written `\"` and `\\`. Newline, carriage return, tab, backspace and form feed are written `\n`, `\r`, `\t`, `\b` and `\f`. Every other character below U+0020 is written `\u00xx` with lower case hex. Every other character, `/` and non ASCII characters among them, is written as itself in UTF-8.
  - A number is written in decimal digits.
  - The text ends with one `\n` after the closing `}`.
  - A file that differs only by `\r\n` line endings counts as the same text. `install --frozen` refuses a lock file whose text differs in any other way (`LOCK_WOULD_CHANGE`). `install` without `--frozen` rewrites it.
  - One difference is accepted. A lock of format 1 whose text is what would be written except for its format number is installed from by `install --frozen`, and left as it is. Any command that writes the lock writes format 2.
- **A field a reader does not know is refused, never dropped.** At the top level or in a module's entry, a reader refuses the lock file by naming the field (`LOCK_FIELD_UNKNOWN`): a rewrite would otherwise lose it. A new field there ships with a new `lockVersion`, unless every older reader refusing it by name is the outcome wanted: `node` was added within version 2 for that reason, since a reader that does not know it cannot run the module.
- **Fields inside `manifest` are kept whole.** A reader ignores those it does not know, except that their numbers must be whole numbers, and a rewrite keeps them.
- **`digest`** lets an install fetch exactly what was locked, even if a tag has since moved.
- **`listed`** is `true` when `add` found the module by name in the modules list. `update` then reads the module's entry in the list again, and takes only a version the list records, whose registry entry has the checksum the list records for it. That checksum is the `digest` above, so it covers the module's file and its manifest ([modules-list.md](modules-list.md)). A writer writes the field only when it is `true`. A reader reads `false` as it reads an absent field. `install`, `check` and `run` never read the list.
  - A lock entry without `listed` is read as one added by address, and `update` takes any version in its range that the registry holds. So deleting the field by hand takes the module out of the list's checks. A change to `lf.lock` in a pull request deserves a look for that reason.
- **`manifest`** is the annotation as the registry holds it. A module that states no `protocolMinor` has none here either.
- **`range`** is always a non-empty string. It is what an update stays within. The rules below say how a range is read, and what the lock records when `add` is given none.
  - Giving `add` no range means it picks the newest release. That is about the command's argument only. The lock never records an empty range.
  - A range is a full version, which holds that version only, or one or two whole numbers joined by `.`, with no leading zero, which hold the releases that begin with them.
  - `0.14` means the newest `0.14.x`.
  - `1` means the newest `1.x.y`.
  - `0.14.2` means exactly that version.
  - Tags that are not versions are ignored.
  - A prerelease is taken only when named exactly.
  - A range of one or two numbers holds versions with any build metadata, and never a prerelease. A full version holds only a version equal to it, build metadata included.
  - Each of major, minor and patch fits in 64 bits, in a version and in a range.
  - Two versions that differ only in build metadata are two versions. Which of them `update` picks is not part of this contract. A reader never picks.
  - When `add` is given no range, the lock records the picked version's compatibility key: `0.14` under 0.x, `1` from 1.0. So an update never crosses a breaking change.
- **A write is atomic.** The lock is written to `lf.lock.partial` beside it and renamed into place. A reader reads only `lf.lock`. The writer removes any `lf.lock.partial` first, even a link, and creates the new one only if no file is there, so it never writes through a link. A writer (`add`, `install`, `update`, `remove`) reads `lf.lock` before it writes, so it refuses a link at `lf.lock` too, and writes nothing. A `lf.lock.partial` left by an interrupted write is replaced by the next write. A write that fails is `LOCK_NOT_WRITTEN`.

## The installed folder

```text
lf-modules/
  @lf/
    airtable/
      lf-module.json     the annotation's text, byte for byte
      module.wasm        a component only
  limiter=@acme/
    postgres/
      lf-module.json
      module.wasm
```

- **A module's folder** is `lf-modules/<scope>/<name>/`, as `node_modules` scopes packages. For a module that fills a role the role leads the scope folder: `lf-modules/limiter=@acme/postgres/`. So the adapter `@acme/postgres` and `limiter=@acme/postgres` have two folders.
- **A folder without `lf-module.json` is not installed.** It is the same as a missing one.
- **A `.partial-*` folder is never an installed module.** The installer writes a module beside its final place as `lf-modules/.partial-<random>/` and renames it into place. A reader ignores every `.partial-*` folder. `add`, `install` and `update` remove every `.partial-*` entry directly inside `lf-modules/` after they write a module.
- **A link is never followed.** `lf.lock` is real, or absent. A reader and a writer refuse a link at `lf.lock` (`LOCK_UNREADABLE`), and a writer writes nothing.
  - Each of `lf.lock`, `lf-module.json` and `module.wasm` must be a regular file. Each of `lf-modules`, the scope folder and the module's folder must be a folder.
  - Anything else that exists there, such as a FIFO or a device, is refused without being read: `LOCK_UNREADABLE` for `lf.lock`, `MODULE_NOT_READABLE` for the rest. Opening one could wait forever, or read without end.
  - The look that tells a link from the rest tells these apart too.
  - `lf-modules` itself, the scope folder, the module's folder and its two files are each real, or absent. A reader and a writer refuse a link at any of these by name (`MODULE_FOLDER_LINKED`), and touch nothing through it.
  - `check` reports a link at `lf-modules` itself, and a link on the path of a module the lock names.
  - A link at a scope folder or module folder the lock does not name is skipped. It is never followed and never removed.
  - A link directly inside `lf-modules/` named `.partial-*` is removed as the link, never through it.
- **Under `lf-modules/`, only a real folder named `@<scope>` or `<role>=@<scope>` that holds real folders counts.** Each of those folders is a module folder. Anything else, a file or a link or a folder whose name starts with neither, is ignored and never removed. The one exception is a `.partial-*` entry directly inside `lf-modules/`, below. `check` warns of a module folder the lock does not name (`MODULE_NOT_LOCKED`), and `install` removes it, and its scope folder when that is left empty.
- **`add`, `install` (not `--frozen`) and `update` list `lf-modules/` in the project's `.gitignore` when they write a module's folder.** If `.gitignore` is a link, or cannot be read as text, they leave it unchanged and print a line saying so. `install --frozen` changes neither `lf.lock` nor `.gitignore`. It does write `lf-modules/`.
- **The order of writes:** `add`, `install` and `update` write a module's folder first and `lf.lock` second. `remove` writes `lf.lock` first and deletes the folder second.
  - An interrupted `add`, `install` or `update` can leave a folder that holds other than what the lock pins: a version the lock does not yet name, or a folder for a module it does not name.
  - An interrupted `remove` leaves a folder the lock no longer names.
  - `listen-fire install` repairs each. It fetches what the lock pins and removes what it does not name.
- **`lf-module.json` is read by the rules for the text of `lf.lock`** (The text must be JSON this contract reads, under The lock file). A file that is not such text is `MODULE_MANIFEST_MISMATCH`. The last of a repeated key counts.
- **The same rules hold for what a registry sends.** The image manifest's bytes, and the text of the annotation `io.github.listen-fire.module`, are each read by them. `add`, `install` and `update` refuse one that is not JSON this contract reads (`MODULE_ENTRY_UNREADABLE`).
- **Text a host does not control is escaped before a person sees it.** Some of it arrives in pull requests.
  - A host shows a person text from five places it does not control: `lf.lock`, a file or folder name under `lf-modules/`, a registry's answer, the command line, and an environment variable such as `LF_MODULES_LIST`.
  - A host that is a library has no command line. What its caller passes, such as the path of the `lf-modules` folder, counts as the command line.
  - Before showing any such text, the host escapes it and cuts it by the escape rule below.
  - One exception: text the host has already checked against a rule of this contract that admits none of the escaped characters may be shown as it is. Those rules are the module name rule, the version rule, the range rule, the registry address rule, and the form of a checksum or a digest.
  - Text that is only required to be text has not passed such a rule. An example is a manifest's own `version` before it is compared with the entry's.
  - Each quoted value is escaped and cut on its own.
  - The wording of a message is each host's own.
  - Every refusal's message contains the name of the field or module it is about, after the escape rule.
  - The escape rule: these characters are written `\u{<hex>}`, with lower case hex and no leading zeros (U+0007 is `\u{7}`): every character of Unicode category Cc (U+0000 to U+001F and U+007F to U+009F), U+061C, U+200B to U+200F, U+2028, U+2029, U+202A to U+202E, U+2060 to U+2064, U+2066 to U+2069 and U+FEFF.
  - Text is counted in Unicode characters (code points), before escaping. Text of more than 120 is cut to its first 120, followed by `…`. Text of exactly 120 is not cut. The `…` is not escaped and not counted.

## The download cache

`listen-fire` keeps what it fetches, so that the next install needs no request. The cache is a convenience. It can be deleted at any time, and what it holds is checked on every read.

- **The cache folder** is `LF_CACHE_DIR`, else `XDG_CACHE_HOME` followed by `/listen-fire`, else `~/Library/Caches/listen-fire` on macOS and `~/.cache/listen-fire` elsewhere. A variable set to the empty string counts as unset. When none applies, nothing is cached.
- **A module's file** is kept at `<cache>/registry/sha256/<64 hex>`, under its checksum, whichever registry sent it.
- **An image manifest** is kept at `<cache>/registry/manifests/<registry>/<repository>/sha256/<64 hex>`, under the registry and the repository that served it. In `<registry>`, a `:` before the port is written `_`. `<repository>` is its parts as folders. So a manifest one registry sent is never taken as another's. A manifest is read from the cache only when it is asked for by digest.
- **Every read is checked.** The SHA-256 of the bytes must be the digest in the file's name. A file that differs, is longer than the limit (4 MiB for a manifest, 64 MiB for a module's file) or is a link is removed, never used, and fetched again.
- **A write goes to `<name>.partial-<random>` and is renamed into place.** A write that fails is ignored.

## How a host verifies, with no network

The cases every reader must decide alike are `conformance/module-lock.json` in `@listen-fire/engine-contracts`, and both hosts run them: `listen-fire` and `@listen-fire/embed`.

For each module the lock names, a host checks, in this order:

1. Nothing on the way is a link: `lf-modules`, the scope folder, the module's folder, `lf-module.json` (`MODULE_FOLDER_LINKED`), looked at in that order. The same look refuses one that is not what it must be, a folder or a regular file (`MODULE_NOT_READABLE`). A path that is not there, or cannot be looked at, ends this step with nothing refused, because nothing below it can be reached. The read in step 2 says why. Step 5 looks at `module.wasm` on its own.
2. The folder exists and holds `lf-module.json` (`MODULE_NOT_INSTALLED`). A path that does not exist is `MODULE_NOT_INSTALLED`. Any other failure to read is `MODULE_NOT_READABLE`. An `lf-module.json` that is not JSON this contract reads is `MODULE_MANIFEST_MISMATCH`.
3. `lf-module.json` parses to the lock's `manifest`: the same JSON value, whatever its key order (`MODULE_MANIFEST_MISMATCH`). The same JSON value means: objects have the same keys with the same values, in any order; arrays have the same items in the same order; strings are the same sequence of Unicode characters once escapes are read, with no normalisation; `true`, `false` and `null` are themselves; numbers have the same digits.
4. The module's kind is one this release installs. Only `component` is (`MODULE_KIND_NOT_INSTALLABLE`). A Node entry has no `lf-module.json`: a host that loads only components refuses it here, before step 1. `@listen-fire/embed`'s `verifyInstalled` answers a Node entry so. Its `loadInstalledModules` leaves a Node entry that fills no role, after the checks of its start, and refuses one held in a role; a Node product starts a Node adapter with `startInstalledNodeModule`, which makes the checks of a start that `listen-fire` makes, except the check of this machine's install record, and makes them again each time it starts the process again.
5. For a component, `module.wasm` is not a link (`MODULE_FOLDER_LINKED`), it exists (`MODULE_NOT_INSTALLED`), it is a regular file and can be read (`MODULE_NOT_READABLE`) and its SHA-256 is the lock's `checksum` (`MODULE_CHECKSUM_MISMATCH`).
6. The module's `protocol` is one the host speaks, and its `protocolMinor` is at most the minor the host speaks (`MODULE_PROTOCOL_UNSPOKEN`). A host speaks one major and the minors from 0 up to its highest ([Versioning](adapter-protocol.md#versioning), and the list of minors under [Minors of version 2](adapter-protocol.md#minors-of-version-2)). An `mcp` entry has no protocol, so this step passes it.

Steps 1 to 5 ask whether the folder matches the lock. Step 6 asks whether this host can run what the lock pins.

- **`check` and `run`** reach step 6 only with an entry that step 4 has not refused. Step 4 refuses every `remote` and `mcp` entry, so only a `component` entry reaches step 6. `check` reports each module's own first refusal, modules taken in byte order of their names.
- **`install`** asks step 6 of every entry in `lf.lock` before it makes any request.
- **`install`** never fetches a file for, or places, a `remote` or `mcp` entry.
  - It refuses the entry with `MODULE_KIND_NOT_INSTALLABLE`.
  - Modules that come before it in the byte order of names may already be placed.

Any difference refuses that module, by name. A host reaches no registry to do this.

A host loads the bytes it hashed. It never reads `module.wasm` a second time to load it. The file could change between two reads. The hosts the module may reach come from the lock's `manifest`, the one the host checked. On the folder path a host keeps the bytes only until the module is loaded, and a host that only checks drops them at once. A verdict that `verifyLockEntry` answers keeps its own copy of the bytes for as long as the verdict lives: reading `bytes` from it copies again, and a load copies once more. A host that caches loaded modules keys the cache by the checksum of the checked bytes.

A host that keeps lock entries and module files in its own storage, with no `lf-modules/` folder, checks one module at a time. `@listen-fire/embed` has `verifyLockEntry({ name, entry, bytes })`, where `entry` is the JSON text of `modules[name]` in `lf.lock` and `bytes` is the module's file. `lockEntryText(lockText, name)` gives that text from the text of `lf.lock`, with every number kept as written. `verifyLockEntry` reads the entry as lock format 2 and makes the checks that hold bytes: the entry's own form (`LOCK_UNREADABLE`, `LOCK_FIELD_UNKNOWN`), the kind (step 4), the checksum (step 5) and the protocol (step 6). It has no folder and no `lf-module.json`, so steps 1 to 3 do not apply. Its texts say "the lock entry given for" and "the bytes given for" the module, and never `lf.lock` or `lf-modules/`. `lockEntryText` reads the lock as a host that holds the folder does (its format and its fields), so a lock of another format is refused in the same words. `verifyLockEntry` copies the bytes once: the copy is what is hashed and what the verdict keeps, so the host's own buffer may change afterwards. `loadVerifiedModules` loads what it answered ready, and refuses a verdict that `verifyLockEntry` or `verifyInstalled` did not make.

`check` and `run` trust a folder that matches the lock. They read no list and ask no registry.

Two lock entries that would be connected under one name are an error `check` reports (`MODULE_NAME_TAKEN`). A module is connected under the part of its name after the last `/`, with every character that is not a lower case letter, a digit or `_` written as `_`. `@lf/google-drive` is connected as `google_drive`. A module that fills a role has its role and `_` in front: `limiter=@acme/postgres` is connected as `limiter_postgres`, so it does not share a name with the adapter `@acme/postgres` (`postgres`). `add` refuses a module that would take a name another has. A project that is loading refuses the same collision between its own modules under `externals/`, the modules in the lock and the built in parts it fills (`MODULE_NAME_TAKEN`). A module of your own named `postgres` under `externals/` and the installed adapter `@lf/postgres` would both read the secrets entry `postgres`, so rename the module of your own. A host that connects modules by their full package name does not apply this rule. `@listen-fire/embed` is one.

A module's allowed hosts are its manifest's `reaches`, plus the scheme, host and port of the install's `--base-url`, as for a bundled component. A manifest that holds `reachesAnyHost` allows any host over https on port 443. The address in the credential field its manifest names as `addressField` is lent per call: a request may reach that address's scheme, host and port only when it belongs to a call made with that credential. A request that names no call (one not sent through the call's `ctx.fetch`) reaches the manifest's hosts and the `--base-url` only. The origin is read from the credential as the call reads it, so a changed address is lent at the next call, and a host's own fetch of a URL a call answered (a file's) is held to what that call may reach. The cases both readers decide alike are `conformance/module-reach.json` (a request's URL, the declared hosts, the flag, the origins lent to every call, the origin lent to the call the request names, and the verdict) and the `reachesAnyHost` cases of `conformance/module-lock.json`.

## A Node module

A module that runs as a Node process is an npm package. The modules list names it in the entry's `node` block ([modules-list.md](modules-list.md)), and `listen-fire add` installs it with npm into `lf-modules/<written name>/`. Its lock entry pins the package by npm's `integrity` for the package's file. The package's `npm-shrinkwrap.json` pins every package below it, each with its own `integrity`. `add`, `install` and `update` take a Node lock entry only as the modules list holds it (`MODULE_NOT_LISTED`). npm fetches the file; listen-fire hashes it itself and compares the list's value, reads the package's name, version and shrinkwrap from inside it (a package file holding anything inside a `node_modules` folder, a link, or a name npm would unpack elsewhere is refused, `NODE_MODULE_PACKAGE_DIFFERS`), and refuses a shrinkwrap entry with no sha512 `integrity`, a link, or an address that is not https on the public npm registry, and a dependency the shrinkwrap does not pin or that is written as anything but a version or range of a registry package (git, a web address, `file:`, `link:`, `workspace:`, an `npm:` alias) (`NODE_MODULE_TREE_DIFFERS`). The person's npm may fetch those files from the registry their own settings name, a mirror; each must still match its pinned `integrity`. npm then installs exactly the shrinkwrap's tree, with no install scripts and no project file read, and both npm's record and the folders on disk must be that tree before the folder takes the module's place. The list entry's two counts are facts of the package's pinned list, its shrinkwrap, so they are the same on every machine, and they are compared before npm installs anything (`NODE_MODULE_LISTING_DIFFERS`). The entry's package count must equal the number of entries under `packages` of the module's own shrinkwrap: the root, which is the module itself, and every other entry not marked `dev: true`; an optional package counts, whether or not npm places it on this machine. A root entry that carries `dev`, `optional`, `devOptional` or `peer` is refused (`NODE_MODULE_TREE_DIFFERS`), since npm never writes those on a root. A root entry that carries no `name` or no `version`, or one that differs from the package being installed, is refused too (`NODE_MODULE_TREE_DIFFERS`); the root's install script is written under the package's own name and the version being installed. The entry's install script list must equal the set of those counted entries whose shrinkwrap entry declares `hasInstallScript`, each written `name@version` once, sorted. A shrinkwrap with no root entry (`""`) is refused (`NODE_MODULE_TREE_DIFFERS`). An entry marked `hasShrinkwrap` or `_hasShrinkwrap` with any value but `false` is refused before npm runs (`NODE_MODULE_TREE_DIFFERS`): npm would read that package's own shrinkwrap, whose packages the list does not pin. A package npm placed whose shrinkwrap entry is marked `dev: true` refuses the install by name (`NODE_MODULE_TREE_DIFFERS`). After npm runs, every package it placed that declares an install script (npm records one, or its package.json declares `preinstall`, `install` or `postinstall`, or it ships `binding.gyp`) must be in that set, or the install is refused naming the package (`NODE_MODULE_TREE_DIFFERS`). A placed package's `package.json` is read as npm reads it (a leading byte order mark is dropped); one that cannot be read as a JSON object refuses the install by name (`NODE_MODULE_TREE_DIFFERS`), never "no install script". The entry's size on disk is not compared. The old folder stays aside until `lf.lock` pins the new one, and is put back if a later step fails. A folder already in `lf-modules/` is never taken as installed. The host does not limit what the process does.

Before the first npm command, `add`, `install` and `update` print a warning to the error stream for each Node module they are about to install: the facts of its list entry (packages, size on disk, the node it needs, the hosts it declares, whether it holds a signing key, its source and commit, the packages that declare an install script), the count, size and install script lines each beginning "The modules list says", and what listen-fire does not limit. Text the entry's author wrote (the any host sentence, the key sentence, the source link) is printed after "Its author says" or "The entry says", inside quotation marks, with a `"` or backslash in it escaped, line breaks and other control characters escaped, and at most 120 characters of it shown. Then, for each such module, the person answers `y` at a terminal to a question asked on the error stream too, so ordinary output sent elsewhere still leaves the warning above it, or `--yes` answers for every one and the warnings are still printed. The question is asked only when both the input and the error stream are terminals. With no terminal and no `--yes`, piped input included, the command is refused by name before npm runs (`NODE_MODULE_NOT_CONSENTED`). `install` and `update` ask about every Node module before they place any module, so a refusal leaves the components of the same lock as they were. `add` of a component still asks the ordinary question and goes ahead on piped input. With the input at a terminal and the error stream sent elsewhere (`2>/dev/null`), nobody could see the warning or the question, so it is refused the same way, saying the warning could not be shown and that `--yes` consents; `--yes` still installs, and still writes the warning to the error stream wherever it goes. Any answer but `y` or `yes` installs nothing either. `install` asks every time it runs: nothing a project ships, the lock or a folder, stands for the person's answer. A build that installs from a committed lock runs `listen-fire install --frozen --yes`: the flag is the build's answer, and the warning is still printed in its log.

The line naming the packages that declare an install script is the list's own work on one machine, Linux on x64. On another machine the same package file can unpack differently, so the line is a fact about that one machine. `listen-fire` runs npm with install scripts off, always, so no script runs during an install on any machine. After the install it reads the person's own disk, and refuses the install (`NODE_MODULE_TREE_DIFFERS`, naming the package) when a package there declares an install script that the list does not name.

### The warning

This is what `add` prints to the error stream for a module the list holds as `@acme/doc`, before the question. The figures come from the list's entry for the version; `<user>` is the name of the user the command runs as, and the node version is the one `node --version` prints.

```
@acme/doc 1.0.0 is a Node module, not a WebAssembly component.
  The modules list says: npm will fetch and install up to 2 packages on this machine, as your user (<user>): 4 kB on disk.
  It runs as a program of its own, on node >=24 (this machine has v24.23.0). npm 10 or later installs it.
  listen-fire does not limit what it does. It can reach any address, read and write any file
  your user can, and start other programs.
  Before each start, listen-fire checks that this machine recorded installing it in this project folder and that npm's
  record of the folder names this version and checksum. It does not check the installed files again.
  Its author says it reaches these hosts: doc.example. listen-fire does not hold it to that.
  The entry says it is built from "https://github.com/acme/doc" at abc1234 (npm's provenance statement).
  npm runs none of the packages' install scripts. The modules list says: 1 of them declares one: lf-fixture-dep@1.0.0.
  Before anything from it runs, listen-fire checks that npm placed exactly the packages its shrinkwrap pins, each with the checksum it pins.
  It checks the list's count of packages and its install scripts against the shrinkwrap, not the size on disk.
  listen-fire modules show @acme/doc --packages lists every package.
Install it? [y/N]
```

- The four lines that begin "listen-fire does not limit" and "Before each start" are listen-fire's own for every Node module. They are never read from the list's entry.
- A module whose entry holds `holdsKey` gets one more line, before the line on its source: `Its author says it holds a key: "<the entry's sentence>"`. The three Google modules (`@listen-fire/document-ai`, `@listen-fire/models` and `@listen-fire/wake-cloud-tasks`) take a service account's private key as a setting and sign with it themselves, so each entry says so ([which modules are still sent a key](signing-in-with-a-key.md#which-modules-are-still-sent-a-key)).
- A module that may reach any host gets `Its author says it may reach any host: "<the entry's sentence>"` in place of the line on its hosts.
- A version whose entry names `capabilities` gets one line for each, after the lines its author's words give and before the line on its source, in the order `state`, `connect`, `models`, `files`. Each says what listen-fire does for a Node process that declares it:
  - `state`: `It declares module state. listen-fire lends a Node module no state.`
  - `connect`: `It declares that it opens connections. listen-fire does not hold a Node module to the addresses in its settings.`
  - `models`: `It may ask your models role for answers; each call is charged to the run.`, the line a component gets.
  - `files`: `It declares files. listen-fire lends a Node module no files.`
- Once npm has placed the package, its install entry must declare the same capabilities, or the install is refused by name (`NODE_MODULE_CAPABILITIES_DIFFER`, [modules-list.md](modules-list.md#what-add-does-with-an-entry)). An install entry that is not there, cannot be read, is not YAML, or gives a `capabilities` that is not a list of names refuses the install (`NODE_MODULE_START_UNREADABLE`, the code a start gives the same entry), such as `` @acme/doc 1.0.0's install entry lf-external.yaml gives a `capabilities` that is not a list of names. Nothing from it ran. Nothing was added. ``
- `add` ends its question with `Add it?`, and `install` and `update` with `Install it?`.

### Starting it

A Node module the lock holds under a role (`ocr=@scope/name`, named in `lf.yaml`'s `core:`) is started by the host as a process module, from the install entry its package ships: the file `node.start` names inside the package, read as a settings file under `externals/` is (`kind: core`, `slot`, `command`, `settings`, `env`). It runs in `lf-modules/<written name>/`, with the `node` on the path, and is given what any process module is given: the variables `PATH`, `MODULE_TOKEN`, `PORT`, `MODULE_SOCKET`, `LF_EXIT_WITH_PARENT`, `LF_HOST_URL` and `LF_HOST_TOKEN` when the host has a door, and the entry's `env`; nothing else of the host's environment, so the host's `NODE_PATH` and `NODE_OPTIONS` do not reach it. `LF_HOST_TOKEN` is a token made for that process alone. The file the package ships may hold `capabilities: [models]`, which is what the host's models door reads to answer the process ([the host's models](adapter-protocol.md#kinds-settings-spend-and-the-hosts-models)); only the package's publisher changes that file. The lock entry and the package's `lf.capabilities` are not read for a Node module's process.

A Node module the lock holds under no role (`@scope/name`) is an adapter or a plugin, and is started the same way, from the install entry its package ships, with the same checks, variables and limits as a module that fills a role. Its install entry says `kind: adapter` or `kind: plugin`, names no `slot`, and gives `command`, `env` and, as a settings file does, `auth`, `webhook` and `capabilities`. A capability listen-fire does not lend to a module of its kind (an unknown name, `connect` on an adapter or a plugin, `files` or `models` on most roles) is refused before anything starts, `MODULE_CAPABILITY_NOT_LENT`, as a component's is. An entry that names a slot is refused before anything starts, `NODE_MODULE_ROLE_DIFFERS`: `<entry> says it fills the <slot> role, and lf.lock holds <name> as an adapter or a plugin. It was not started.` Verifying the lock runs the checks a start makes and starts nothing; checking a program that connects the module starts it, because the program check reads its manifest. A program connects it by its name in the lock, `` connect `@scope/name` using <credential> ``. Its process holds an `LF_HOST_TOKEN` of its own, and the host's models door answers it when its install entry declares `models`.

After a checked install that `lf.lock` then pins, `add`, `install` and `update` write a record of it for this user on this machine: the project folder's real path, the module's written name and role, the package, version and `integrity` placed, and a value of 256 random bits. The same value is written into listen-fire's own file `lf-modules/<written name>/.lf-install`, after every check of the install passed. listen-fire never prints it. It is kept in `listen-fire/node-installs/` in the user's state folder (`$XDG_STATE_HOME`, else `~/Library/Application Support` on macOS and `~/.local/state` elsewhere), where the folder is made 0700 and each record and `.lf-install` 0600. `remove`, and a component added under the same name, delete it.

`LF_INSTALL_RECORDS_DIR`, a full path, names another folder for the records; a relative path is refused. listen-fire creates that folder, its records and `.lf-install` with the read bits the process's umask gives, and never leaves one of them writable by its group or others: it clears those two write bits on the folder after creating it, and makes each file without them, so an install under a umask of `002` writes records its own start accepts. So an image build that installs as one user can leave records a second user reads: run the build with a umask such as `027` and a group both users share (or `chown` the folder and `lf-modules/` to the running user), and the running process sets `LF_INSTALL_RECORDS_DIR` to the same folder. No flag or project file changes this. listen-fire's tests change the umask, not the user, so the second user is not tested.

Wherever the records are, a start refuses a record file or its folder that its group or others may write (`NODE_MODULE_RECORD_WRITABLE`, naming the path and its mode): such a record could have been written by someone other than this machine's install. Only the mode's write bits are read, not an access list.

Before every start of its process the host checks what is on disk at that moment, and refuses by name before anything of the module runs. That is its first start, and each start again after it crashed or was stopped for being idle; the file the start runs is the one just checked, and a refused start fails the call that needed it:

- this machine's record names this project folder and what `lf.lock` pins; a cloned or moved project folder has none (`NODE_MODULE_NOT_INSTALLED_HERE`; the remedy is `listen-fire install`, which shows the warning and asks);
- the folder's `.lf-install` holds the value of that record; a project deleted and cloned again at the same path ships a folder with no value or another one (`NODE_MODULE_NOT_INSTALLED_HERE`);
  (`add`, `install` without `--frozen`, and `update` list `lf-modules/` in `.gitignore`; where it is not ignored, `.lf-install` can be committed and cloned, which is harmless to this check: the value starts nothing without this machine's own record of the same install, and a clone carries no record.)
- npm's record of the folder, `lf-modules/<written name>/node_modules/.package-lock.json`, still names the locked version and `integrity` (`NODE_MODULE_NOT_INSTALLED_HERE`);
- nothing named `node_modules` (a folder, a file or a link) sits directly in a folder above the module's own folder, up to and including `lf-modules/`: `lf-modules/<role>=@<scope>/node_modules` and `lf-modules/node_modules` (`NODE_MODULE_LOOKUP_ABOVE`);
- the install entry's `env` sets, comparing names in ASCII upper case (a letter outside ASCII is simply another name), no name that begins `NODE_`, `LD_`, `DYLD_` or `npm_config_`, and none of `HOME`, `PATH`, `OPENSSL_CONF`, `MODULE_TOKEN`, `PORT`, `MODULE_SOCKET`, `LF_EXIT_WITH_PARENT`, `LF_HOST_URL` and `LF_HOST_TOKEN` (`NODE_MODULE_ENV_REFUSED`);
- the install entry, and the file its `command: [node, <file>, ...]` starts, are inside the package's folder once links are followed (`NODE_MODULE_START_OUTSIDE`), and the command has that form (`NODE_MODULE_START_UNREADABLE`);
- the entry's `slot` is the role the lock gives the module (`NODE_MODULE_ROLE_DIFFERS`);
- the `node` on the path is at or above the lowest version the version's `engines` names (`NODE_MODULE_NODE_MISSING`). An upper limit in the range is ignored, so `>=24.20.0 <25` admits Node 26. The `engines` text is still recorded and compared as written.

The host does not hash the installed files again before a start: a file changed by hand inside `node_modules` is not caught. Node looks for a package the module's own tree lacks in every `node_modules` folder above it, so the project's own `node_modules` and any `node_modules` in a folder above the project (`~/node_modules`, `/node_modules`) stay reachable: packages there can be loaded by a module that asks for a name its tree lacks.

### What listen-fire does not limit

For a WebAssembly component, listen-fire sends the module's web requests only to the hosts it declares, counts them, and ends a call that runs too long. A Node module is a program the host starts, and listen-fire does none of that around it:

- **Addresses.** It opens its own connections, to any address. The hosts the list shows are what its author says it reaches.
- **Files and programs.** It can read and write any file the user who runs listen-fire can, and start any program.
- **Memory.** Nothing limits it.
- **Time.** listen-fire stops waiting for an answer at the call's time limit and fails the call. The program goes on until it ends by itself.
- **Requests.** The count of web requests is the one the module states in its answer, or one for each call when it states none ([run limits](run-limits.md)). Example: a Node module that calls a vendor five times in one answer and says nothing is counted as one request.
- **The installed files** are not hashed again before a start (see Starting it).

What listen-fire still holds for it:

- Nothing from a package runs while it is installed: npm runs with install scripts off, always.
- Every package is the one its shrinkwrap pins, with the checksum it pins.
- The records a walk keeps are counted by the engine, whatever answered.
- A role module's answer is held to the same size limit as a WebAssembly module's ([run limits](run-limits.md)).
- The credential values it needs are sent on each call, and it is lent no module state and no file bodies in this release.

### Refusals of an install

Each is raised by `add`, `install` or `update` before `lf.lock` is written, and leaves the folder and the lock as they were. The message ends with that.

| Code | When |
|---|---|
| `MODULE_NOT_LISTED` | The lock pins a Node version the list no longer holds with that integrity, or the list has no entry. |
| `NODE_MODULE_NOT_CONSENTED` | No `--yes`, and nobody to answer: the input or the error stream is not a terminal. |
| `NODE_MODULE_NPM_MISSING` | There is no npm on the path (`LF_NPM` names another), or `npm --version` says less than 10. Raised before anything is written. |
| `NODE_MODULE_NODE_MISSING` | No `node` on the path, or one older than the lowest version the version's `engines` names. Raised by `add` before npm runs, and again by a start. |
| `NODE_MODULE_NOT_FETCHED` | npm could not fetch the package, for example with no network. Its last lines are in the message. |
| `NODE_MODULE_INTEGRITY_MISMATCH` | The file npm fetched for the package, or for a package below it, is not the one the list or the shrinkwrap pins. |
| `NODE_MODULE_SHRINKWRAP_MISSING` | The published file holds no `npm-shrinkwrap.json`. |
| `NODE_MODULE_PACKAGE_DIFFERS` | The `package.json` inside the file names another package or version, or the file is one listen-fire will not unpack (above). |
| `NODE_MODULE_TREE_DIFFERS`, `NODE_MODULE_LISTING_DIFFERS` | The packages npm placed, their install scripts, or the list's counts are not what the shrinkwrap pins (above). |
| `NODE_MODULE_HOSTS_DIFFER` | The `lfNode` block of the module's `package.json` does not say the hosts the list's entry says. |
| `NODE_MODULE_CAPABILITIES_DIFFER` | The package's install entry declares a capability the list's entry for the version does not name, or the reverse. |
| `NODE_MODULE_START_UNREADABLE` | The package's install entry is not there, cannot be read, is not YAML, or gives a `capabilities` that is not a list of names. |

### `update` and `remove`

- **`update`** moves a Node module to the newest version its range holds in the list's `node` block. It prints the warning and asks only for a module that would move, and not with `--dry-run`. With `--yes` it prints the warning and asks nothing. A refusal for want of an answer leaves every module as it was. The lock keeps no hosts, so `update` has no `UPDATE_NEW_HOSTS` for a Node module: the warning for the new version lists its hosts again.
- **A list entry that names another npm package** than the lock pins is `MODULE_SOURCE_DIFFERS`: run `remove`, then `add`.
- **A version of the other kind** (a component where the lock pins a Node module, or the reverse) is `UPDATE_KIND_CHANGES`, naming `listen-fire add <name>@<version>`. `add` shows what the module now is and asks, with the Node warning only when the new version is a Node module.
- **`remove`** deletes the lock's entry, this machine's install record and `lf-modules/<written name>/`. It leaves credentials alone and does not edit `lf.yaml`: a `core:` line that names the module stays until you delete it.

### What `modules show` prints

`listen-fire modules show <module> [--packages] [--json]` says what a module is, from two places. Before it is installed, from the list's entry (one request to the list). Once the lock pins it, from `lf.lock` and the installed folder, with no network and no npm. A name nothing in the project holds is looked up in the list. When the list could not be asked, the command prints `listen-fire: no module "<name>" is installed here or bundled with this listen-fire; listen-fire modules lists them` on its own line, then the reason on the next line (`The modules list could not be read at <address>: <why>.`).

A WebAssembly component says one sentence, after `reaches:` in a role module's text and after `installed here as <name>` in an adapter's:

```
@acme/weather 1.2.0 is a WebAssembly component. listen-fire runs it inside its own process and
sends its web requests only to the hosts it declares (api.weather.example).
```

A component that declares it may reach any host says instead:

```
@acme/relay 1.0.0 is a WebAssembly component. listen-fire runs it inside its own process and
lets it send web requests to any host. Its author says why: "<the author's sentence>"
```

When it also names hosts, the sentence ends with ` It also names: <hosts>.`

A Node module before it is installed prints the warning above without its question, then:

```
npm package: @lf-test/doc-module@1.0.0, checksum sha512-... (as the modules list records it)
not installed here: listen-fire add @acme/doc
```

The same module once `lf.lock` pins it:

```
@acme/doc 1.0.0 is a Node module, not a WebAssembly component. Installed here: lf-modules/@acme/doc.
  npm package: @lf-test/doc-module@1.0.0, checksum sha512-... (lf.lock)
  Installed here: 2 packages (the module included), 2 kB on disk, counted from npm's record of what it placed, lf-modules/@acme/doc/node_modules/.package-lock.json.
  It runs as a program of its own, on node >=24 (this machine has v24.23.0).
  listen-fire does not limit what it does. ...
  Its package says it reaches these hosts: doc.example. listen-fire does not hold it to that.
  npm ran none of the packages' install scripts. Its shrinkwrap says: 1 of them declares one: lf-fixture-dep@1.0.0.
  The modules list states its source, its revision and any key it holds; lf.lock does not record them.
  listen-fire modules show @acme/doc --packages lists every package.
```

The "..." stands for the other three lines of the warning that name what listen-fire does not limit.

- A module whose install entry declares capabilities gets one line for each after the line on its hosts, the warning's line for a Node module after `Its install entry says: `, such as `  Its install entry says: It may ask your models role for answers; each call is charged to the run.` Before install, the warning's lines come from the list entry.

- `Installed here` is printed only when a start would take the folder as this machine's own install: this machine holds its install record, the folder carries the recorded value, no `node_modules` folder lies above it, and npm's record names the lock's package. Otherwise the first line is `@acme/doc 1.0.0 is a Node module, not a WebAssembly component. Not installed on this machine.`, the next is `  A start of it would be refused (NODE_MODULE_NOT_INSTALLED_HERE): <the start's own text>`, and then come only the lock's lines (the npm package, the node it needs, the lines that say what listen-fire does not limit, and the sentence about the list). No fact is read from the folder. A folder a start would take, whose npm record is not the lock's package, says `Not installed in this folder: <why>. listen-fire install installs it, and shows what it may do before it asks.`
- After install, the count is of the packages npm placed, taken from npm's record of them, and the size is measured on the folder. When the shrinkwrap pins another number, the count line ends with ` Its shrinkwrap pins 3, the number the modules list gave: npm leaves out the packages that are not for this system.` (the folder holds fewer) or ` ...: the folder holds more than that.`
- **`--packages`** adds a blank line, `packages (N, the module included):`, and one `  name@version` line for each package, the module first and then by name and version. After install N is the number npm placed, and the lines are those packages. Before install N is the list's count, and it runs the person's own npm to fetch the package's file into a scratch folder and installs nothing; it refuses by the install's refusals (a missing npm, a file that is not the list's checksum, a count that differs). It is refused for a module that is not a Node module.
- **`--json`** has `from` (`the modules list` or `lf.lock and the installed folder`), `runs` (`component` or `node`), `installed`, `installedAs`, `package`, `start`, `integrity`, `engines`, `packages` (after install, the number npm placed), `pinnedPackages` (the shrinkwrap's count, `null` when no fact was read from the folder), `installedBytes`, `installScripts`, `source`, `revision` (`null` after install), `reaches`, `anyHost`, `reachesAnyHost`, `holdsKey`, `capabilities` (the list entry's before install, the install entry's after, `null` when no fact was read from the folder), `problem` (for a folder a start would refuse, `NODE_MODULE_NOT_INSTALLED_HERE: <text>`; the exit code stays 0), `doesNotLimit` (the four lines), and with `--packages` `packageList`.

## Changes

- **Version 1:** first version, in the release that ships `listen-fire add`. A name is found in [the modules list](modules-list.md), and a lock entry may carry `listed`. A registry entry may carry the annotation `org.opencontainers.image.source`. A writer's config blob and JSON texts follow [What a writer writes](#what-a-writer-writes).
- **Version 2 (listen-fire 0.18):** a module that fills a role is written `role=@scope/name`. A manifest may hold `role`. A lock key is the written form, and the folder of a module that fills a role is `lf-modules/<role>=@<scope>/<name>/`. The scope `@builtin` is refused in a lock key and in a manifest, and when a module is added or published. A reader reads formats 1 and 2, and a writer writes 2. A format 1 lock holds no role key. `install --frozen` installs from a lock of format 1 that differs from the written form only in its format number, and does not rewrite it. A release before 0.18 refuses a lock of format 2 (`LOCK_FORMAT_UNKNOWN`). This change adds these refusals:
  - `MODULE_NAME_RESERVED`: a name under `@builtin/` is given to `add`, `install` or `modules publish`, is named by a registry entry's manifest that is added, or is the `name:` or `module:` of a settings file under `externals/`. A key or a manifest name under `@builtin/` in a lock is `LOCK_UNREADABLE` instead.
  - `MODULE_NAME_INVALID`: a `core:` value in `lf.yaml` writes a role, or a `name:` or `module:` in a settings file under `externals/` starts with `@` and is not a module name. `modules publish` also gives it for an `lf.name` that holds `=`.
  - `MODULE_NAME_TAKEN` is also given when a project loads, for two modules that would read one secrets entry (see Names).
  - `BUILTIN_NAME_RETIRED` is also given by `check`, for a secrets entry that records a built in part's name from before 0.18.
  - `MODULE_ROLE_NOT_SUPPORTED`: this release is asked to run or publish a module that fills a role it does not run (it runs the limiter), or a command that does not take a module that fills a role is given one (see `role` under The module manifest).
  - `MODULE_CONTRACT_MISMATCH`: a manifest names a role while its file offers the adapter contract.
  - `LOCK_UNREADABLE` now also covers a role key in a format 1 lock, and a key and a manifest that disagree on the role.
- **Unreleased** (listen-fire 0.18; within version 2): a lock entry may be a Node entry, `node` in place of `source`, `digest`, `checksum` and `manifest`. A release before it refuses such a lock by name (`LOCK_FIELD_UNKNOWN`, naming `modules.<name>.node`), so the format number did not change.
- **Unreleased** (listen-fire 0.18; within version 2): a module that fills the limiter role is run and may be published. `capabilities` may name `connect`. New refusals: `MODULE_CAPABILITY_NOT_LENT`, `ADDRESS_SETTING_INVALID`, `TLS_ROOTS_INVALID`, `LIMITER_NODE_RETIRED`. `MODULE_ROLE_NOT_SUPPORTED` names the roles that run, and `MODULE_CONTRACT_MISMATCH` also covers a file that offers another role's contract, no role's, or more than one ([a module that fills a role](role-modules.md)).
- **0.18.1** (within version 2): `@listen-fire/embed` runs the installed module its `roles` option names for the models, judge, files or ocr role. It refuses a named module that is not installed in that role (`MODULE_NOT_INSTALLED`), a name with its role written in (`MODULE_NAME_INVALID`, new), and a judge that declares `models` with no models role named (`MODELS_ROLE_EMPTY`).
