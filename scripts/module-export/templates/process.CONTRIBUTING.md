# Contributing

You want to fix the {{title}} module, which lives in this repository.

You need Node 24.23.0, the version `.nvmrc` names. It comes with corepack, which runs the pnpm version this repository names.

## The module's folder

The module is the folder `modules/{{name}}`. It is a process module: its `package.json` has no `lf` block, and an install entry, `lf-external.yaml`, sits beside it. listen-fire starts the module from the command in that file. So this repository publishes the npm package `{{npmName}}` and nothing else. Left out, because a process module has none of them: {{leftOut}}.

The folder holds:

- `package.json`, the npm package. `files` must list every install entry, so that the package carries them.
- The install entries, `lf-external*.yaml`. Each names the place it fills (its `slot`), the command listen-fire runs, and the settings `listen-fire connect` asks for.
{{#if hasUnitTests}}
- The unit tests, `*.unit.test.ts`. The jest setup is `jest.config.base.cjs`, in the root folder.
{{/if}}
- `tsconfig.build.json`, the settings for building the npm package into `dist/`. The command in each install entry runs a file in `dist/`.
- `CHANGELOG.md`, what each version changed.

You install listen-fire's packages from npm, as any module author does, and import them by their published names.

## Check the module

From the root folder:

```
corepack pnpm check modules/{{name}}
```

The check installs the packages `pnpm-lock.yaml` lists. {{installScripts}} It type-checks the module and runs its unit tests. It builds the npm package, packs it, and checks it as npm would receive it. It says, by name, each step it leaves out for a process module: the NOTICE of bundled packages, the component build, the publish dry run and `listen-fire modules test`.

To try the module against listen-fire packages that are not released yet, build listen-fire in your checkout of its repository, then run this from the root folder of this repository:

```
LF_PROGRAMS=<checkout>/target/debug/listen-fire scripts/against-local-engine.sh <checkout> <empty folder>
```

It packs listen-fire's packages from your checkout and installs them in a copy of this repository, with no network. It runs the check, then puts the npm package in the `externals/` folder of a new project, as an operator would, and shows that listen-fire starts the module and gets an answer from it. Its last line names every step it left out.

## Send a change

A fix is a pull request to this repository. GitHub checks the module when the pull request changes it.

## Releases

A maintainer releases the module. They raise `version` in its `package.json`, merge that into `main`, and push a tag on that commit named after the folder and the version, such as `{{name}}-v{{nextVersion}}`. Pushing the tag runs three jobs. The test job installs the repository's packages ({{installScripts}}), runs the module's tests, builds the npm package and packs it. The verify job, in a fresh checkout where none of the repository's packages is installed, works out which module the tag names itself, makes the package's list from the committed `pnpm-lock.yaml`, and refuses the packed file unless every file in it is a file of the module at that commit with the same bytes (or the repository root's `LICENSE`, which `pnpm pack` copies in), that list, or a file under `dist/`, and its `package.json` is the committed one in every field but those `pnpm pack` moves out of `publishConfig` (an extra install entry or a script at the top of the file is refused by name). It then installs the file the way `listen-fire add` does and compares it with its list, and refuses it for anything `listen-fire add` or a start of the module refuses of a package: a package the list does not pin, a package npm placed whose install script (or `binding.gyp`) the list does not flag (a package npm places only on another system is not fetched here: the modules list's check reads it from its own file), an `lfNode` block that does not say the hosts as host names, an install entry that fills no role, starts anything but `node` and a file inside the package, or sets a variable that changes what node loads in its `env`. Each refusal names the code listen-fire gives it. When it passes, it prints, for each install entry, the facts of the modules list entry for this version: the package count and the install script list, with the hosts, the checksum, the Node range, the size and the capabilities the install entry declares (`capabilities`, left out when it declares none). The package count of a Node version is the number of entries under `packages` of the module's own shrinkwrap: the root, which is the module itself, and every other entry not marked `dev: true`; an optional package counts, whether or not npm places it on a person's machine. A shrinkwrap with no root entry (`""`), a root that carries `dev`, `optional`, `devOptional` or `peer` at all, or a root whose `name` or `version` is not the one in the module's `package.json` is refused; so is a placed package whose entry is marked `dev: true`. Its install script list is the SET of those counted entries whose shrinkwrap entry declares install scripts (`hasInstallScript`), each written `name@version` (one that sits at two places is written once), sorted. The modules list's check and `listen-fire add` hold the entry to the same two counts (both land in the same release). The build needs the installed packages, so code run in the test job (a dependency's, say) can shape the files under `dist/`; the verify job ties everything else in the file to the commit, and does not judge those files. The publish job, the one that holds the right to publish, runs three actions (`actions/checkout`, `actions/setup-node`, which downloads Node itself, and `actions/download-artifact`), git, Node, npm and this repository's scripts, and installs no package and runs no installer. Each action in the workflow is pinned by commit hash on its `uses:` line, with the version that hash was on 2026-12-21 in the comment after it; a newer version is taken by changing the hash by hand. The verify and publish jobs download the earlier job's files to a folder outside their checkout, and `scripts/take-handed-files.mjs` takes exactly the files expected; anything else in the download (a script, an `.npmrc`, a `package.json`) is refused by name. It stages the file the verify job judged, refusing any file whose checksum differs from the one it passed, and a maintainer approves it on npmjs.com. Nothing else is published.

A published version is never replaced. To change the module after its release, release a new version.
