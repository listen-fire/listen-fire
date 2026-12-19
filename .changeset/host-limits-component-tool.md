---
"@listen-fire/engine": minor
---

listen-fire counts each web request of a WebAssembly component that declares `hostLimits` against the limits the component declares, per credential, module, install or team. A request waits for a place for at most 120 seconds. A 429, or a 503 with a `Retry-After`, from the provider holds that credential's next requests. Before, listen-fire refused such a component by name. The three numbers are set with `LF_MODULE_REQUEST_WAIT_MS` (120000), `LF_MODULE_REQUESTS_ASKING` (8) and `LF_MODULE_DECLARED_LIMITS` (16); a value that is not a positive whole number stops listen-fire before it starts. See the adapter protocol's "The limits door".

### Breaking

- A component may make no web request while it answers its `manifest` call. This holds for every component, whether or not it declares `hostLimits`. A component that does fails to start with `listen-fire sends no web request for a module's manifest call`. No module in this repository does.
- A module may declare at most 16 limits. A module that declares more is refused when it starts, with `LF_MODULE_DECLARED_LIMITS` named.
- An external's name may not contain a bar `|`. Rename the folder under `externals/`. The name begins every rate limit key, and a bar would let one name end where another begins.
