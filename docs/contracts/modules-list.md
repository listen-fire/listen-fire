# The modules list

A module is found by name through a list: one JSON file per module, held in a repository. The file says where the module is published, which hosts it may send requests to, and every released version with the checksum of that release. `listen-fire add @scope/name` reads the file, and installs only a release the file records.

This page is the format of an entry, and what the program does with one. It carries no version number of its own: no field of an entry or of `lf.lock` states one, and changes are listed under [Changes](#changes). The lock file is [module-lock.md](module-lock.md). The registry entry that a checksum covers is [A registry entry](module-lock.md#a-registry-entry).

- **Who reads this:** `listen-fire` (`add`, and `update` of a module added by name), and anyone who keeps a copy of the list.
- **What is not here:** how a module gets into the list. That is the guide in the list's repository, and [Writing a module](../writing-a-module.md#get-it-listed).
- **The list holds no module.** It holds no file and no registry entry, only the name, the address, the hosts and one checksum for each version. What a project installs is fetched from the address.

## An entry

An entry is a file at `list/@<scope>/<name>.json` in the list's repository. The path is the module's written name with `.json` after it ([Names](module-lock.md#names)). For a module that fills a role the role leads the path: `list/limiter=@acme/postgres.json`. The path joined from the entry's `name` and `role` must equal the path asked for.

```json
{
  "name": "@acme/weather",
  "address": "ghcr.io/acme/weather",
  "hosts": ["api.weather.example"],
  "source": "https://github.com/acme/weather",
  "versions": {
    "0.1.0": "sha256:9f2c…64 hex digits…"
  }
}
```

```ts
interface ListEntry {
  name: string;                       // "@acme/weather": the plain name the module gives itself
  role?: string;                      // "limiter": present for a module that fills a role
  address: string;                    // a registry address, as `listen-fire add` takes one
  hosts: string[];                    // every host the module may send requests to
  source?: string;                    // a link to the module's source: for people, never read by the program
  versions: { [version: string]: string };  // "0.1.0": "sha256:<64 lower case hex digits>"
}
```

- **`name`** is the module's plain name ([Names](module-lock.md#names)), with no role in it. An entry whose `name` is `limiter=@acme/postgres` is refused (`MODULES_LIST_ENTRY_INVALID`): the role goes in `role`, and `name` stays `@acme/postgres`.
- **`role`** is one of the ten roles, and is absent for an adapter or a plugin.
- **`name` and `role` joined as the written form must equal what was asked for.** A role is never read from a name. An entry for `limiter=@acme/postgres` says `"role": "limiter"`, and an entry that holds a `role` is not the answer to a plain name. A `role` that is not text is refused.
- **A name under `@builtin/` is refused before the list is read** (`MODULE_NAME_RESERVED`).
- **`address`** is a registry address by the rules of [Names](module-lock.md#names). The program fetches the module from there and from nowhere else.
- **`hosts`** lists each host the module may send requests to, written as the module's `reaches` writes it: a plain DNS name of lower case letters, digits, `-` and dots. An entry that lists anything else is refused when it is read (`MODULES_LIST_ENTRY_INVALID`). It may be empty.
- **`reachesAnyHost`** is optional, and holds the same sentence as the module's manifest when the module declares one ([module-lock.md](module-lock.md#the-module-manifest)). `add` and `update` allow a module that declares it only when the entry holds the same text, byte for byte. The entry's field alone allows nothing. A value that is not text of 1 to 300 characters makes the entry unusable (`MODULES_LIST_ENTRY_INVALID`).
- **`versions`** holds every released version the list offers, each with the checksum of its release.
  - A key is a semantic version. The value is `sha256:` and 64 lower case hex digits. An empty object is valid, and offers nothing.
  - The checksum is the SHA-256 of the registry's entry for that version. The entry holds the module's manifest, with its hosts and its protocol, and the checksum of its file. So the checksum covers everything a project gets. It is the entry's `digest` in `lf.lock`.
  - `listen-fire modules publish` prints the line to add, and `--json` holds the value as `digest`.
- **`node`** is optional. It lists the versions published as an npm package that runs as a Node process ([A Node module](module-lock.md#a-node-module)).
  - It holds `package` (the npm package name), `start` (the install entry in the package the host starts, a file name ending `.yaml` with no `/`) and `versions`.
  - Each key of `versions` is a semantic version. Each value holds the facts the list's check found when it installed that version: `integrity` (npm's checksum of the package's file, `sha512-` and the base64 of 64 bytes), `engines` (the Node versions it runs on, as the package's `engines.node`, such as `>=24.20.0`; `add` and every start admit a Node at or above the range's lowest version and ignore an upper limit, and the text is compared as written), `packages` (the number of entries under `packages` of the module's own shrinkwrap: the root, which is the module itself, and every other entry not marked `dev: true`; an optional package counts, whether or not npm places it on this machine), `installedBytes` (a whole number, measured where the list's check installed it), `installScripts` (the set of those counted entries whose shrinkwrap entry declares `hasInstallScript`, each written `name@version` once, sorted), `source` (an https address) and `revision` (7 to 64 lower case hex digits). Every fact but `capabilities` is required.
  - `capabilities` is optional: the capabilities the version's install entry (the file `start` names) declares in its own `capabilities`, spelled as there, such as `["models"]`. An entry with no `capabilities` declares none. A name this listen-fire does not lend makes the entry unusable (`MODULES_LIST_ENTRY_INVALID`), with the words a module's own declaration gets: `its "capabilities" for 1.0.0 names "<name>", which this listen-fire does not lend (it lends: state, connect, models, files)`. So does a `capabilities` that is not a list of text.
  - An entry with `node` may leave out `address` and `versions`. When it has either it has both.
  - A version listed both in `versions` and in `node.versions` makes the entry unusable. `add` picks the newest version either block lists.
- **`holdsKey`** is optional: a sentence of 1 to 300 characters saying what signing key the module holds itself. It is shown before a Node module is installed.
- **`source`**, and any field this page does not name, is ignored by a reader. It does not make an entry invalid. A listen-fire before 0.18 ignores `node` and `holdsKey`, so it reads an entry with only `node` as one with no `address` (`MODULES_LIST_ENTRY_INVALID`).

## Where the list is read

- **The setting** is the environment variable `LF_MODULES_LIST`. Its value is the address of a copy of the list's `list` folder. Unset, or set to the empty string, it is `https://raw.githubusercontent.com/listen-fire/modules/main/list`. Trailing `/` characters are dropped.
- **An entry's address** is `<base>/<written>.json`, with the written name as typed: `<base>/@acme/weather.json`, or `<base>/limiter=@acme/postgres.json` for a module that fills a role.
- **The base is an `https` address**, or an `http` address whose host is `localhost`, `127.0.0.1` or `[::1]`. It holds no user name, password, query or fragment, and no control character or space. A value that is anything else, or is not text, is `MODULES_LIST_ADDRESS_INVALID`.
- **One request is made:** a GET with no header, so no token is sent. A redirect is not followed. The program waits 30 seconds at most. The body of the answer is at most 64 KiB.
- **The answer is read as follows.**
  - Status 200: the body is the entry.
  - Status 404: the module is not in the list (`MODULE_NOT_LISTED`).
  - A redirect, any other status, no answer, or no answer in 30 seconds: the list cannot be read (`MODULES_LIST_UNREACHABLE`).
  - Status 200 with a body of more than 64 KiB, a body that is not JSON, one that is not an object, a field that is missing or of the wrong kind, a `name` and `role` that do not join to the name asked for, an `address` that is not a registry address, or a `versions` that is not as above: the entry cannot be used (`MODULES_LIST_ENTRY_INVALID`).
  - An answer with any other status is read by its status, whatever the length of its body.
- **Text from the list is escaped before a person sees it,** by the rule in [module-lock.md](module-lock.md#the-lock-file), and so is the value of the setting.

## What `add` does with an entry

`add` reads the list only when it is given a name. Given an address, it reads no list.

For `listen-fire add @scope/name[@range]` and `listen-fire add role=@scope/name[@range]`, in this order:

1. It reads the entry. Each refusal above stops `add` before any request to a registry.
2. It picks the newest version the entry lists that the range holds. With no range, a prerelease is never picked. A prerelease is picked only when named exactly. The registry is never asked which versions exist. None fits: `MODULE_VERSION_NOT_LISTED`, which names what was asked and what the list holds.
3. It reads the registry's entry for that version at the entry's `address`. The module's manifest must give the module the name that was asked for (`MODULE_NAME_MISMATCH`). It also refuses, before any file is fetched, an entry that is unreadable, a module of a kind this release does not install, and a protocol this release does not speak. Those refusals belong to [module-lock.md](module-lock.md#how-a-host-verifies-with-no-network) and are the same for a module added by address.
4. It compares the registry entry's digest with the checksum the list records for that version, as text. A difference is `MODULE_CHECKSUM_NOT_LISTED`. This comes before the hosts, because the hosts in a replaced release are not the ones its author released.
5. It compares the manifest's `reaches` with the entry's `hosts`, each item as text, byte for byte. Nothing is lowered, trimmed or expanded. A manifest names each host as a plain DNS name, and a manifest that holds anything else is refused before this step, so no pattern is ever compared. A host the entry does not list: `MODULE_HOST_NOT_LISTED`, with or without `--yes`. A manifest that holds `reachesAnyHost` while the entry holds no such field, or other text, is `MODULE_HOST_NOT_LISTED` too.
6. It reads `lf.lock`. A module of that name already pinned from another address is `MODULE_SOURCE_DIFFERS`, and a name that would be connected as another module's is `MODULE_NAME_TAKEN` (see [Names](module-lock.md#names) and [How a host verifies](module-lock.md#how-a-host-verifies-with-no-network)). Run `remove` first for either.
7. It prints what the module may reach and asks, as `add` does for any module. Nothing is fetched until then.
8. It writes the module and `lf.lock`, and the lock entry carries `listed: true`.

A refusal at any step places nothing and changes neither `lf.lock` nor `lf-modules/`.

**When the newest version the range holds is in the entry's `node` block,** steps 3 to 5 and 8 are other steps, because there is no registry entry, no manifest and no `reaches` to compare. `add` instead: refuses an `lfNode` block in the package that does not say the entry's hosts (`NODE_MODULE_HOSTS_DIFFER`); prints the warning and asks (step 7, [the warning](module-lock.md#the-warning)); runs the person's own npm; checks what npm placed against the entry and the package's shrinkwrap ([A Node module](module-lock.md#a-node-module)); and writes a lock entry with `node` and `listed: true`.

- **The warning prints a line for each capability the version's entry names, before any npm command.** Each line says what listen-fire does for a Node process that declares it ([the warning](module-lock.md#the-warning)). `models` prints `It may ask your models role for answers; each call is charged to the run.`, the line a component that declares it gets. `connect` prints `It declares that it opens connections. listen-fire does not hold a Node module to the addresses in its settings.`, and `state` and `files` say that listen-fire lends a Node module none.
- **Once npm has placed the package, its install entry must declare exactly the capabilities the version's entry names.** A capability on one side only refuses the install (`NODE_MODULE_CAPABILITIES_DIFFER`), naming the module, the capability and the side that has it:
  - `@acme/doc 1.0.0 declares the capability models in its install entry lf-external.yaml, and the modules list does not say so. Nothing from it ran. Nothing was added.`
  - `The modules list says @acme/doc 1.0.0 declares the capability models, and its install entry lf-external.yaml does not. Nothing from it ran. Nothing was added.`
  - An install entry that is not there, cannot be read, is not YAML, or gives a `capabilities` that is not a list of names refuses the install too (`NODE_MODULE_START_UNREADABLE`, the code a start gives the same entry): `@acme/doc 1.0.0's install entry lf-external.yaml is not YAML (<why>). Nothing from it ran. Nothing was added.`
  - The folder npm placed is removed, and neither `lf.lock` nor this machine's install record is written. `install` and `update` make the same check. A project that holds the name as the other kind takes the new kind through `add <name>@<version>`, which asks the question of the new kind.

- **A module added by name is not replaced by adding its address.** `add <address>` refuses a module whose lock entry has `listed: true` and the same source (`MODULE_ADDED_BY_NAME`). Run `listen-fire remove <name>` first. Otherwise a person could take a version the list does not hold, without a word.
- **A module added by address and then by name** becomes listed, and the list's checks apply to it from then on.
- **The output says how the module was found:** `<name> is in the modules list, published at <address>.` for a name, and `You gave its address, so it is not from the modules list.` for an address.

## What `update` does with an entry

`update` reads the list for a lock entry with `listed: true`, and for no other. A module added by address updates as it did before.

For each such module, in this order:

1. It reads the entry for the module's name, as `add` does. A refusal stops that module, and the others go on.
2. The entry's `address` must be the lock's `source`. If not, `MODULE_SOURCE_DIFFERS`: the list now names another address. To move to it, `remove` the module and `add` it again.
3. It picks the newest listed version the lock's `range` holds. None: `MODULE_VERSION_NOT_LISTED`. A pick that is not newer than the pinned version leaves the module as it is.
4. It reads the registry's entry for the pick, and makes the checks of `add` step 3 on it (`MODULE_NAME_MISMATCH`, and the refusals that module-lock.md owns). Then it applies the checksum (`MODULE_CHECKSUM_NOT_LISTED`), the entry's `hosts` (`MODULE_HOST_NOT_LISTED`), and the rule that a version may not reach a host the pinned version did not (`UPDATE_NEW_HOSTS`), in that order. The checksum comes first for the reason in `add` step 4.

- **A Node module** is moved by `update` in the same order: step 2 compares the entry's `node.package` with the lock's (`MODULE_SOURCE_DIFFERS` when they differ), and step 4 is the install of [A Node module](module-lock.md#a-node-module), with its warning and question, only for a module that moves. The lock keeps no hosts for a Node module, so `UPDATE_NEW_HOSTS` is not raised for one: the warning lists the new version's hosts.
- **A newest version of the other kind** than the lock pins, a Node version where it pins a component or the reverse, is `UPDATE_KIND_CHANGES`. Nothing is placed, and the message gives `listen-fire add <name>@<version>`, which shows what the module now is and asks.
- **An entry that is gone** (404) is `MODULE_NOT_LISTED`. The message says the module is no longer in the list, that it was not updated, and that the project keeps running the version it has.
- **A list that cannot be read** is `MODULES_LIST_UNREACHABLE`, with the same words about what was not updated.
- **`update` exits 1** when it refused any module, and it still moves the others.

## What a project keeps doing

- **`install`, `check` and `run` never read the list.** They work from `lf.lock` and `lf-modules/`, and refuse a file that does not match the lock. So a list that is down, a copy that moved, or an entry that was removed changes nothing for a project that has the module.
- **Only `add` of a name and `update` of a listed module need the list.** When it cannot be read, each stops and says why. `add` of an address still works.
- **Removing or changing an entry changes no project.** A lock file pins the module's address, version and file. A later `update` of a listed module is the first thing that notices.
- **Editing a listed module's entry in `lf.lock` by hand takes it out of the list's checks.**
  - `install` never reads the list. It fetches the registry entry the lock's `digest` names, from the lock's `source`, and installs it when that entry hashes to the digest and holds the lock's `manifest` and `checksum`. So an entry whose `version`, `digest`, `checksum` and `manifest` were changed together installs a release the list does not hold. A changed `source` fetches from that address.
  - `update` checks the module again only when it moves it to a newer listed version, which writes the whole entry anew. An entry whose `version` is the newest the list holds in its `range`, or higher, is left as it is. A changed `source` makes `update` refuse the module (`MODULE_SOURCE_DIFFERS`).
  - Deleting `listed` takes the module out for good: `update` then reads the registry's tags, and takes a version the list does not hold.
  - A change to `lf.lock` in a pull request deserves a look for that reason.

## What the program checks

The program makes the checks above, and none other for the list. It does not read the module's source, and it does not know whether an entry's hosts are right: people review that when an entry is added, or when its hosts or its address change. A later version that keeps both is listed without anyone reading its source. It does not sign anything.

Three checks of a registry's answer hold for every module, listed or not, and are in [module-lock.md](module-lock.md): the entry fetched by a digest hashes to that digest, the file hashes to the checksum the entry names, and `install`, `check` and `run` refuse a file that does not hash to the lock's checksum. The list adds one: the entry the registry serves for a version is the entry the list recorded. So an author cannot replace a version that was released, and cannot change the hosts of one.

## Refusals

Each code is stable. The text is the program's own. The codes below are every one that `add` of a name, `add` of the address of a listed module, or `update` of a listed module raises because of the list or an entry.

| code | when |
|---|---|
| `MODULES_LIST_ADDRESS_INVALID` | `LF_MODULES_LIST` is not an `https` address, or an `http` address on this machine. |
| `MODULES_LIST_UNREACHABLE` | The list gave no answer, did not answer in 30 seconds, sent the request elsewhere, or answered any status but 200 and 404. |
| `MODULE_NOT_LISTED` | The list has no entry for the name (`add`), or has dropped it (`update`). |
| `MODULES_LIST_ENTRY_INVALID` | The answer is not an entry for the name asked. |
| `MODULE_VERSION_NOT_LISTED` | The entry lists no version the range holds. |
| `MODULE_NAME_MISMATCH` | The registry's entry for the version holds a module with another name than the one asked for (`add` and `update`). |
| `MODULE_HOST_NOT_LISTED` | The version reaches a host the entry does not list (`add` and `update`). |
| `UPDATE_NEW_HOSTS` | `update` picks a version that reaches a host the pinned version did not, or that newly declares `reachesAnyHost`. The message gives the command that shows the host and asks: `add <name>@<version>` for a module added by name, and `add <address>@<version>` for one added by its address. |
| `MODULE_CHECKSUM_NOT_LISTED` | The registry's entry for the version is not the one the list recorded (`add` and `update`). |
| `NODE_MODULE_CAPABILITIES_DIFFER` | The install entry of the Node package npm placed declares a capability the version's entry does not name, or the reverse (`add`, `install` and `update`). |
| `NODE_MODULE_START_UNREADABLE` | The install entry of the Node package npm placed is not there, cannot be read, is not YAML, or gives a `capabilities` that is not a list of names (`add`, `install` and `update`). |
| `UPDATE_KIND_CHANGES` | `update` picks a version of the other kind than the pinned one: a Node module where a component is pinned, or a component where a Node module is. |
| `MODULE_ADDED_BY_NAME` | `add <address>` of a module whose lock entry has `listed: true` from that address. |
| `MODULE_SOURCE_DIFFERS` | `add <name>` when the project already holds that name from another address, and `update` when the entry names another address than the lock's source. |

Other codes can stop the same commands, and the list does not own them. The refusals of a Node module's install, such as `NODE_MODULE_NPM_MISSING` and `NODE_MODULE_INTEGRITY_MISMATCH`, are in [A Node module](module-lock.md#refusals-of-an-install). The module's own entry and file, its kind and its protocol are in [module-lock.md](module-lock.md#how-a-host-verifies-with-no-network) (`MODULE_ENTRY_UNREADABLE`, `MODULE_KIND_NOT_INSTALLABLE`, `MODULE_PROTOCOL_UNSPOKEN`), a name another module has is there too (`MODULE_NAME_TAKEN`), and `add` raises `MODULE_TWO_SOURCES` when a settings file under `externals/` also names the module. Reaching a registry raises the `REGISTRY_` codes, such as `REGISTRY_NOT_FOUND` and `REGISTRY_CHECKSUM_MISMATCH`. All of these are the same for a module added by address.

## Changes

- **The release that ships the modules list:** first version. `add` of a name reads an entry. `modules publish` always takes `--to`, because the program no longer maps any name to an address.
- **listen-fire 0.18:** an entry may hold `node`, the versions published as an npm package, and `holdsKey`.
- **listen-fire 0.18.1:** a version in `node.versions` may hold `capabilities`. An entry without it declares none, so a Node package whose install entry declares one is refused (`NODE_MODULE_CAPABILITIES_DIFFER`) until its entry names it. A package whose install entry cannot be read is refused at install (`NODE_MODULE_START_UNREADABLE`).
- **listen-fire 0.18:** an entry may hold `role`, and a module that fills a role has its entry at `list/<role>=@<scope>/<name>.json`. `name` and `role` joined must be the written name asked for. `add` refuses a name under `@builtin/` before it reads the list.
