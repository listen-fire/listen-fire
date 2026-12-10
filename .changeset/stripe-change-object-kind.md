---
"@listen-fire/stripe": patch
---

A Stripe delivery whose object is not the kind its event type is about (an `invoice.paid` carrying a customer) runs nothing. Before, it ran a change that held no object, though the change's edge to its object promises exactly one.

A signed delivery the module cannot use (that one, a typed event with no `data.object`, or a body that is JSON but no event the module reads, such as a thin event) is answered 200 with the reason as `ignored`, and `listen-fire serve` logs why. Only a body that is not JSON is answered 400 (`not_json`, where it was `not_a_stripe_event`). Stripe retries a delivery answered 400 for days.
