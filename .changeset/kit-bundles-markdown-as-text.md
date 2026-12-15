---
"@listen-fire/module-kit": minor
---

`lf-build-component` bundles a `.md` file a module imports as its text, so a module built as a WebAssembly component (which reads no disk) can keep its prompts as files beside its code: `import system from './prompts/system.md'` gives the file's text. `judge=@lf/model` keeps its prompts so.
