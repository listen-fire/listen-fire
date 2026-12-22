# Contributing

You want to fix the {{title}} module, which lives in this repository. [Writing a module](https://github.com/listen-fire/listen-fire/blob/main/docs/writing-a-module.md) shows you how to write a small module and use it in a program. This repository already has the setup that page has you make by hand, so this page says only what is different here.

A module for another system lives in its author's own repository, and is found by name through [the modules list](https://github.com/listen-fire/modules). [Get it listed](https://github.com/listen-fire/listen-fire/blob/main/docs/writing-a-module.md#get-it-listed) says how to list one.

You need Node 24.23.0, the version `.nvmrc` names. It comes with corepack, which runs the pnpm version this repository names.

## The module's folder

The module is the folder `modules/{{name}}`. The scripts here work on a folder under `modules/`, and {{title}} is the only one here. They require its `lf.name` to be `{{lfName}}`. {{title}}'s folder holds:

- `package.json`. `lf.name` is `{{lfName}}`, and `lf.component`, `lf.reaches` and `lf.kit` are as the page on writing a module describes them. [The section on `lf.kit` in the adapter protocol](https://github.com/listen-fire/listen-fire/blob/main/docs/contracts/adapter-protocol.md#what-you-declare-lfkit) lists every key.
{{#if publishTo}}
- `package.json` also has `publishTo`, the registry address the module is published to: `{{publishTo}}`. `publishTo` is a field of this repository's scripts. listen-fire does not read it. The scripts give it to `listen-fire modules publish --to`, which always needs an address.
{{/if}}
{{#unless publishTo}}
- `package.json` has no `publishTo` yet. It is the registry address the module is published to. `publishTo` is a field of this repository's scripts. listen-fire does not read it. The scripts give it to `listen-fire modules publish --to`, which always needs an address.
{{/unless}}
- `component.ts`, where the WebAssembly build starts. Run `corepack pnpm build:component` in the module's folder to build it, with the files it imports, into `{{componentFile}}`.
{{#if hasFake}}
- `{{fakeFile}}`, a fake {{title}}: a server on your machine that answers as {{title}} does. `listen-fire modules test` starts it.
{{/if}}
{{#unless hasFake}}
- No fake of {{title}}: the module sends no requests to a vendor, so `listen-fire modules test` starts nothing.
{{/unless}}
{{#if hasKitWrites}}
- `kit-writes/`, the programs `listen-fire modules test` runs to write.
{{/if}}
{{#if hasKitCalls}}
- `kit-calls/`, the programs `listen-fire modules test` runs to call the module.
{{/if}}
{{#if hasUnitTests}}
- `__test__/*.unit.test.ts`, the unit tests. {{title}}'s jest setup is `jest.config.base.cjs`, in the root folder.
{{/if}}
{{#if npmPackage}}
- `tsconfig.build.json`, the settings for building the npm package into `dist/`, beside the WebAssembly file.
{{/if}}
- `CHANGELOG.md`, what each version changed.

{{#if npmPackage}}
{{title}} is an npm package.

{{/if}}
{{#unless npmPackage}}
{{title}} is not an npm package: it is a WebAssembly file published to a registry, and its `package.json` says `"private": true`.

{{/unless}}
Here you install the module kit and listen-fire's other packages from npm, as any module author does. Import them by their published names, such as `@listen-fire/module-kit/define`, as the page on writing a module does.

## Check a module

From the root folder:

```
corepack pnpm check modules/{{name}}
```

{{#if npmPackage}}
The check installs the packages `pnpm-lock.yaml` lists. {{installScripts}} It type-checks the module and runs its unit tests. It builds the npm package and the WebAssembly file, and checks the npm package as npm would receive it. Then it runs a publish dry run with the newest listen-fire, and `listen-fire modules test` with each of the two releases below.
{{/if}}
{{#unless npmPackage}}
The check installs the packages `pnpm-lock.yaml` lists. {{installScripts}} It type-checks the module and runs its unit tests, for each of those the module's `package.json` has a script for. It builds the WebAssembly file. Then it runs a publish dry run with the newest listen-fire, and `listen-fire modules test` with each of the two releases below.
{{/unless}}
{{#if hasRole}}
{{title}} fills the host role `{{role}}`. The check runs `listen-fire modules test` on it with each of the two releases below, as it does for any module, and fails when that run fails. It has no npm package, so the check does not build or pack one.
{{/if}}
{{#if needsDatabase}}
The `{{role}}` role keeps its count in a database, and `listen-fire modules test` never has a default one. Start a Postgres you can throw away, and give its address in `{{databaseVariable}}`: the run leaves its rows there. For example, `{{databaseVariable}}='postgres://user:password@127.0.0.1:5432/lf_kit?sslmode=disable' corepack pnpm check modules/{{name}}`. Without `{{databaseVariable}}` the check fails at `modules test` and says so. The check workflow starts a Postgres for its job, and gives its address there.
{{/if}}

The check installs each listen-fire release it needs into `.programs/`. To check with a listen-fire you built yourself, such as one built from listen-fire's own repository, name it in `LF_PROGRAMS`. The check then uses it in place of both releases:

```
LF_PROGRAMS=/path/to/listen-fire corepack pnpm check modules/{{name}}
```

## The two releases the check uses

Projects run different versions of listen-fire, so {{title}} is tested with two releases, both from `programs.json`:

- `newest`, the newest release.
- The oldest release the check can use. The adapter protocol is the set of messages between listen-fire and a module, and a module states the version it needs. `minors` lists the first release that speaks each version. The check uses that release, or `tooling` when `tooling` is later, because `tooling` is the first release with every command the check runs: `modules show`, `modules publish` and `modules test`.

A project can run a module with any release that speaks the version the module states. Testing with the oldest of those releases catches a module that works only with the newest.

{{#if npmPackage}}
## Try the modules against an engine change

To test the modules here with listen-fire packages that are not released yet, build listen-fire in your checkout of its repository with `cargo build -p listen-fire`, then run this from the root folder of this repository:

```
LF_PROGRAMS=<checkout>/target/debug/listen-fire scripts/against-local-engine.sh <checkout> <empty folder>
```

It packs listen-fire's packages from your checkout into the empty folder and installs them in a copy of this repository. It runs every check on {{title}}, loads its npm package in Node, publishes it to a fake registry, and adds it by its address to a new project, all with the listen-fire that `LF_PROGRAMS` names.

The script publishes to the fake registry by setting `LF_PUBLISH_TO`. When it is set, `scripts/push-component.sh` pushes to that address instead of `publishTo`, and says so on stderr before it sends anything. Use it the same way to publish to a registry of your own while you try the scripts. GitHub Actions refuses it: if a shell of yours still exports `LF_PUBLISH_TO`, unset it before you publish for real. It fetches nothing, so every other package must already be on your machine, in pnpm's store and its cache.
{{/if}}

## Send a change

A fix is a pull request to this repository. When you open a pull request, GitHub checks {{title}} when the pull request changes it. A change outside `modules/`, such as to `programs.json` or a script, checks it too. A change to a Markdown file outside `modules/`, such as this guide, checks nothing.

## Releases

A maintainer releases a module. They raise `version` in its `package.json`, merge that into `main`, and push a tag on that commit named after the folder and the version, such as `{{name}}-v{{nextVersion}}`. Pushing the tag runs five jobs, each from a fresh checkout:

- The test job installs the repository's packages ({{installScripts}}), type-checks the module and runs its unit tests. It hands nothing on.
- The verify job runs the whole check (`scripts/check-module.sh`) with no cache, which installs the listen-fire releases it uses with their installer. It uploads exactly the WebAssembly file{{#if npmPackage}}, the npm tarball{{/if}} and their checksums, and hands on no verdict and no checksum. It can read the repository and nothing else.
- The judge job runs three actions (`actions/checkout`, `actions/setup-node`, which downloads Node itself, and `actions/download-artifact`), each pinned by commit hash on its `uses:` line, with the version that hash was on 2026-12-21 in the comment after it (a newer version is taken by changing the hash by hand), then git, Node and this repository's scripts; it installs no package, runs no installer, installs no listen-fire and restores no cache. It downloads the verify job's files to a folder outside its checkout, and `scripts/take-handed-files.mjs` takes exactly the files it expects; anything else in the download is refused by name.{{#if npmPackage}} It judges the packed npm file with `scripts/judge-packed.mjs --component`: every file in it must be a file of the module at the tagged commit with the same bytes, the repository's `LICENSE`, or under `dist/`, its `package.json` must be the committed one but for what `pnpm pack` moves out of `publishConfig`, and the WebAssembly file in it must be the one the verify job uploaded.{{/if}} It hands on the checksum of each file. The judge does not cover the built files: the WebAssembly file and anything under `dist/` are the word of the verify job that built them. It can read the repository and nothing else.
- The push-component job takes the WebAssembly file the same way and refuses it unless it is the file the judge job handed on. It installs listen-fire with its installer and pushes the file to {{#if publishTo}}`{{publishTo}}`{{/if}}{{#unless publishTo}}the registry address in `publishTo`{{/unless}} with `scripts/push-component.sh`, which prints the line for the modules list. It can read the repository and write its packages. It holds no npm right and does not wait for an approval. The upload of the WebAssembly file to the container registry runs with no approval: nothing installs that file until a pull request to the modules list names it with its checksum and a maintainer approves that pull request. The npm step waits for approval as before.
{{#if npmPackage}}- The publish job starts once the WebAssembly file is in the registry. It waits until a maintainer approves it on GitHub when the owner has given the `release` environment required reviewers (a setting of the repository on GitHub, which the export does not make). It downloads the files the verify job uploaded with `actions/download-artifact`, takes the npm tarball the same way, refuses it unless it is the file the judge job handed on, and uploads it to npm with `scripts/publish-module.sh`. It runs three actions (`actions/checkout`, `actions/setup-node`, which downloads Node itself with the npm it bundles, and `actions/download-artifact`), each pinned by commit hash on its `uses:` line as above, then git, Node, npm and this repository's scripts; it installs no package and runs no installer. The npm package waits there until a maintainer approves it on npmjs.com.{{/if}}{{#unless npmPackage}}- The publish job stages nothing: {{title}} fills a role, so it has no npm package.{{/unless}}

listen-fire is fetched by version tag, in the verify and push-component jobs; this repository holds no checksum of its installer.

If a run pushed the WebAssembly file and then failed on npm, re-run its failed jobs on GitHub. The rerun keeps the verify job's files and the judge job's checksums. A rerun of the push-component job finds the same file in the registry and passes, and the publish job then stages on npm. Once the run's files have expired, run the publish workflow by hand from the tag with `npm_only` checked: it pushes nothing, and npm gets a second build of the same source.

The file published is the file the check tested.

A published version is never replaced. To change a module after its release, release a new version.

## Get a release listed

A release is addable by name only when the modules list records it. The push prints the line to add as soon as the registry holds the release. A rerun that finds the release already pushed prints it too, and a release by hand (`scripts/publish-module.sh`) prints it again as its last lines. The log of the push-component job on GitHub holds it:

```
"{{nextVersion}}": "sha256:<checksum of the release>"
```

That is the checksum of the release, which covers the module's file and its manifest, as `listen-fire modules publish` printed it, and `--json` holds it as `digest`: it is listen-fire's report of what it pushed (the script holds the module's file to the tested one by its own checksum, not the digest). Add the line to `versions` in `list/{{lfName}}.json` in [the modules list](https://github.com/listen-fire/modules) with a pull request, newest first. The guide's section [Get it listed](https://github.com/listen-fire/listen-fire/blob/main/docs/writing-a-module.md#get-it-listed) describes the pull request and what reviewers look at.

{{#if publishTo}}
Until the release is listed, a project adds it by its address:

```
listen-fire add {{publishTo}}@{{nextVersion}}
```
{{/if}}
