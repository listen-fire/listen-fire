# listen-fire module for {{title}}

You connect a listen-fire program to {{title}} through this module. This repository is where the module lives: its code is in `modules/{{name}}`.

Once the modules list has an entry for {{title}}, you add it to a listen-fire project by name.

```
listen-fire add {{#if hasRole}}{{role}}={{/if}}{{lfName}}
```

{{#unless hasRole}}
{{#if publishTo}}
Until the list has its entry, you add it by its address:

```
listen-fire add {{publishTo}}@{{version}}
```

{{/if}}
{{/unless}}
`add` finds the module in [the modules list](https://github.com/listen-fire/modules), which records where each module is published and the checksum of every release.{{#unless hasRole}}{{#if publishTo}} You add a release the list does not record yet by its address, as above.{{/if}}{{/unless}}

{{#if hasHosts}}
The module may send requests to {{hosts}}. This is `lf.reaches` in `modules/{{name}}/package.json`.
{{/if}}
{{#unless hasHosts}}
The module sends no requests to other hosts: `lf.reaches` in `modules/{{name}}/package.json` is empty.
{{/unless}}

{{#if publishTo}}
The module is published as a WebAssembly file to GitHub's container registry, at `{{publishTo}}`. This is `publishTo` in `modules/{{name}}/package.json`. To see what a publish would do before anything is published, build the module with `corepack pnpm build:component` in its folder, then run this from the root folder:

```
listen-fire modules publish modules/{{name}} --dry-run --to {{publishTo}}
```
{{/if}}
{{#unless publishTo}}
`modules/{{name}}/package.json` has no `publishTo` yet. It is the registry address the module is published to, and the scripts here read it. To see what a publish would do before anything is published, build the module with `corepack pnpm build:component` in its folder, then run this from the root folder, with the address in place of `<registry address>`:

```
listen-fire modules publish modules/{{name}} --dry-run --to <registry address>
```
{{/unless}}

The dry run prints the module's name and version, the adapter protocol it needs, the hosts it may send requests to, and the size and checksum of its file. It publishes nothing.

{{#if npmPackage}}
The module is also an npm package, for software that loads modules in Node, such as listen-fire's hosted platform. The npm package is `{{npmName}}`.
{{/if}}
{{#if hasRole}}
The module fills the host role `{{role}}`, so it is written `{{role}}={{lfName}}` wherever a module's name is typed.
{{/if}}

A release becomes addable by name when its line is in the modules list. [CONTRIBUTING.md](CONTRIBUTING.md) says how, and how to fix the module.
