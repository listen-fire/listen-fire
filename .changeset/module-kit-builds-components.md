---
"@listen-fire/module-kit": minor
---

The published module kit can build a module's WebAssembly component: it ships the command `lf-build-component` and the component's world. The build needs `esbuild` and `componentize-qjs`, which are optional peers of the kit. A module's author adds both to the module's own `devDependencies`. A host that only runs modules installs nothing new. When a tool is missing, the command names it and prints the command that adds it.
