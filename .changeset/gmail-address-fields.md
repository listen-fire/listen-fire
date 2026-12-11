---
"@listen-fire/gmail": minor
---

A message has three read only fields that hold addresses alone, in lower case: `From Address` (text), `To Addresses` and `Cc Addresses` (lists of text). They exist because `To`, `Cc` and `From` hold each header entry as written, so `List.includes(m.To, "rita@acme.com")` misses a recipient written `"Rita" <rita@acme.com>`. Write ``m.`From Address` == "rita@acme.com"`` or ``List.includes(m.`To Addresses`, "rita@acme.com")`` with the address in lower case.

In a walk they reach Gmail as `from:`, `to:` and `cc:` searches. Those searches find more than the test keeps (`to:` also finds a message with the address on another recipient header), so a walk with one of them and a `LIMIT` reads up to 100 messages and the engine keeps the first ones that pass. A listen filtered by an address polls as any other listen does, and fires only for a message whose address matches.
