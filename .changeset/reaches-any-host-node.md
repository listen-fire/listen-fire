---
"@listen-fire/module-kit": minor
"@listen-fire/embed": minor
"@listen-fire/engine-contracts": minor
---

A module may declare `lf.reachesAnyHost`, one sentence of 1 to 300 characters saying why it cannot name the hosts it reaches. The Node host then lets the module's requests, and the URLs it hands its host to fetch, go to any host over https on port 443. Plain http, other ports and redirects stay refused for a host the module does not name, and the address a name resolves to is not checked.

- `@listen-fire/embed` reads `reachesAnyHost` from a lock's manifest by the rules listen-fire reads it by (any other value, `true`, `false`, `null` and `""` included, makes the lock unreadable), and `VerifiedModule` gains `reachesAnyHost: string | null`.
- `@listen-fire/module-kit`: `ComponentLoading` gains `reachesAnyHost?: boolean`, `ReachableHosts` gains `anyHost`, and `componentImports` takes `reachesAnyHost`. A copy of a component loaded for named hosts never answers a load that asks for any host, or the reverse.
- `@listen-fire/engine-contracts` ships `conformance/module-reach.json`, the cases both hosts decide a request by, and `module-lock.json` gains cases for `reachesAnyHost`.
