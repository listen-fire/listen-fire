---
"@listen-fire/whatsapp": minor
---

The package declares `lf.reachesAnyHost`: Meta serves media from links on hosts its documentation does not name, so listen-fire lets the module's requests go to any host over https on port 443, and shows the sentence of why when the module is added. The access token goes to the link Meta's answer names when the link is over https with no user info in it, on any host; it no longer goes only to hosts `lf.reaches` names. A redirect from the link is still refused by name. `downloadMetaMedia` no longer takes `reaches`, and `tokenHosts` is gone.
