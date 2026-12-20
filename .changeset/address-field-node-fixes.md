---
"@listen-fire/module-kit": patch
"@listen-fire/embed": patch
"@listen-fire/engine-contracts": patch
---

Fixes to how the Node host lends a credential's address.

- A request to an IPv6 address written in a long form (`http://[0:0:0:0:0:0:0:1]:9/`, `https://[2001:0db8::1]/`) is answered to the module. It was sent and then refused as a followed redirect, with a message that named the embedding program's `ctx.fetch`.
- A module that names an address field (`lf.addressField`) and declares a `jwtBearer` credential is refused when it loads, with the text listen-fire's command line tool gives, since the host would send the token it makes to an address a customer typed.
- A request whose URL holds a user name or password is refused before the platform's `fetch` is called, naming the origin only. That `fetch` rejects such a URL with a message that repeats it.
- A file the module hands its host that the credential's address does not lend says so in the call's log, with the origin only.
- `connect` refuses a credential with two fields that differ only in letter case and both match the address field. A lock whose manifest fills a role and names an address field is refused, as listen-fire refuses it.
- The error for a file the host could not read (a refused or failed fetch of a module's file) names the file's origin only: its path and query are left out, since a signed link's query can be a key.
- A TypeScript adapter's `readHandedFile` refuses a file URL that holds a user name or password before fetching it, naming the origin only.
- A request that names a call that is not running is refused with "the call it names is not running".
- `engine-contracts`: `conformance/module-reach-node.json` holds the cases only Node's default of `lendAnyAddress: false` answers, and `conformance/module-reach.json` gains two long form IPv6 cases.
