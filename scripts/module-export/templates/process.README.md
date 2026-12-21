# listen-fire module for {{title}}

This repository is where the {{title}} module lives: its code is in `modules/{{name}}`.

The module is a Node program that listen-fire starts as a process of its own. It is published as the npm package `{{npmName}}`, and nowhere else: it has no WebAssembly file, so it is not in a container registry or in the modules list, and `listen-fire add` does not install it.

You install it in a listen-fire project by hand. The package ships an install entry for each place it can fill:

{{entries}}

The command in an install entry runs `node` from that folder, so the machine that runs listen-fire needs Node 24, as the package's `engines` says. Install the package in the folder with `npm install {{npmName}}`. The package carries `npm-shrinkwrap.json`, which pins every package `listen-fire add` installs for it, peers included, at the versions the module's own tests ran on; a person who installs the package with npm directly gets its peers at whatever version npm picks that day. The module's own README, `modules/{{name}}/README.md`, says what it does and what each setting means.

[CONTRIBUTING.md](CONTRIBUTING.md) says how to check the module, fix it and release it.
