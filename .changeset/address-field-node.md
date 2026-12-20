---
"@listen-fire/module-kit": minor
"@listen-fire/embed": minor
"@listen-fire/engine-contracts": patch
---

A module whose package names the credential field that holds its server's address (`lf.addressField`) is lent that address's scheme, host and port in the calls made with that credential, and in no other call. Before, one customer's `baseUrl` let every later call of every customer reach that host on any port. On a Node host a customer's address is lent over https on port 443 unless the embedding program sets `lendAnyAddress`, since a credential's fields are the customer's. listen-fire does not check whether an address is on a private network.

What breaks for an embedding program:

- A credential field named `baseUrl` no longer lends anything by its name. Pass the package's `lf.addressField` as `addressField` to `loadComponentModule` or `loadComponentBytes`. `loadInstalledModules` reads it from `lf.lock`.
- A customer's address over plain http, or on a port other than 443, needs `lendAnyAddress: true` (`loadComponentModule(path, { addressField, lendAnyAddress: true })`, `loadInstalledModules(folder, { lendAnyAddress: true })`). Without it, `connect` refuses the address and names it, and a request to it is refused with the reason in the call's log.
- An address with a user name or password in it is refused at `connect`, and lends nothing to a call.
- `@listen-fire/module-kit`: `InstanceCalls.userHosts` and `hostsOfBaseUrl` are gone. Each running call's entry carries the origins lent to it. `ReachableHosts.user` is now `origins`, a list of origins. `mayReach` takes an origin, `fetchAsModule` takes the URL as written, and `refusedUpdateFields` takes the address field, which a module may not update. `LoadedComponent.fetch` takes `{ url, credentialAddress }`. The loaded module definition carries `addressField` and `lendAnyAddress`. `urlAsTheHostReadsIt` moved to `module-kit/lent_address`, with `originOf` and `lentAddress`.
- `@listen-fire/embed`: `VerifiedModule` gains `addressField: string | null`. A lock whose manifest names a field the host reads as its own, or no field name, is refused by name.
- `@listen-fire/engine-contracts`: a case of `conformance/module-reach.json` may say `lendAnyAddress`, the host setting its verdict assumes.
