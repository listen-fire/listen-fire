---
"@listen-fire/attio": patch
---

A record reference attribute that holds one record (a person's company) answers the entries that are active now and skips any Attio marks as no longer holding, so a run is not failed over a value Attio has replaced. If two entries are active on an attribute Attio calls single valued, both are answered and the run fails by name. `"Lead" IN c.Categories` on a multiselect attribute is now pushed to Attio as the same filter `c.Categories == "Lead"` sent, instead of fetching every record and filtering them in the engine. `List.includes(c.Categories, "Lead")` (and the same on `Domains` or an email address list) is pushed as that same filter, and every attribute that holds several values now declares `contains` among its filter abilities.
