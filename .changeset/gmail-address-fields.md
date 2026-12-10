---
"@listen-fire/gmail": minor
---

A message has three read only fields that hold addresses alone, in lower case: `From Address` (text), `To Addresses` and `Cc Addresses` (lists of text). They exist because `To`, `Cc` and `From` hold each header entry as written, so `List.includes(m.To, "rita@acme.com")` misses a recipient written `"Rita" <rita@acme.com>`. Write `m.`From Address` == "rita@acme.com"` or `List.includes(m.`To Addresses`, "rita@acme.com")` with the address in lower case.

In a walk they reach Gmail as `from:`, `to:` and `cc:` searches. A listen on one of them narrows its poll by the same search, so "new mail from this address" fetches only matching mail; the address test itself is still judged exactly over each message.
