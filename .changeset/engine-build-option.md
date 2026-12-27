---
"@listen-fire/embed": patch
---
`createEmbeddedHost({ engineBuild: 'small' })` runs the process on the size build of the engine file (`movement.small.wasm`, about 40% fewer gzipped bytes, programs about 1.4 times slower); with no option the host runs the speed build. The peer floor on `@listen-fire/movement-lang` is 0.18.3, the release that has `useEngineBuild` for the host to call.
