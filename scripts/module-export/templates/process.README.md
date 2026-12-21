# listen-fire module for {{title}}

This repository is where the {{title}} module lives: its code is in `modules/{{name}}`.

The module is a Node program that listen-fire starts as a process of its own. It is published as the npm package `{{npmName}}`. It has no WebAssembly file, so there is nothing of it in a container registry.

## Install it

{{install}}

The command in an install entry runs `node` from that folder, so the machine that runs listen-fire needs Node 24, as the package's `engines` says. The package carries `npm-shrinkwrap.json`, which pins every package it needs, peers included, at the versions the module's own tests ran on. When it is installed from the modules list, exactly that list is installed, less any optional or platform package npm leaves out on that machine. When you install it with `npm install` yourself, its peers come at whatever version npm picks that day. The module's own README, `modules/{{name}}/README.md`, says what it does and what each setting means.

[CONTRIBUTING.md](CONTRIBUTING.md) says how to check the module, fix it and release it.
