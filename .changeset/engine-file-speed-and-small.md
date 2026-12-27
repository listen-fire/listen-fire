---
"@listen-fire/movement-lang": patch
---
The engine file `movement.wasm` is built for speed (optimisation level 3): a program runs about 1.4 times faster and a call about 1.7 times faster, for a file about 60% larger gzipped. `movement.small.wasm`, beside it, is the engine built for size as `movement.wasm` was before. In Node, `useEngineBuild('small')` makes the process run it; elsewhere pass its bytes or URL to `initEngine`. The parser's own file `movement_parser.wasm` is unchanged.
