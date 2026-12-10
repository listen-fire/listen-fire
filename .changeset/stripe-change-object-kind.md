---
"@listen-fire/stripe": patch
---

A Stripe delivery whose object is not the kind its event type is about (an `invoice.paid` carrying a customer) is answered 400 and runs nothing. Before, it ran a change that held no object, though the change's edge to its object promises exactly one.
