// The fake Stripe for the module test kit (`lf.kit.fake`), and for a project
// run against by hand:
//   node --require tsx/cjs modules/stripe/__test__/serve_fake.ts [apiKey]
// Prints `listening <url>` once it answers and its account is seeded.
//
// The kit reads the fields and links of only the first three records of each
// list, newest first, so the Stripe docs' own customer, invoice, subscription
// and charge (the newest of each, every link between them pointing at the
// others) come first. The kit also needs one list long enough for a second
// page: Stripe pages by 100, so the account holds 101 customers, the rest
// older than the first. Every record is at a fixed time, so every fresh fake
// answers as the last did.

import { startFakeStripe } from './fake_stripe';
import { stripeCharge, stripeCustomer, stripeInvoice, stripeInvoicePayment, stripeSubscription } from './fixtures';

const CUSTOMERS = 101;

async function main(): Promise<void> {
  const fake = await startFakeStripe({ apiKey: process.argv[2] ?? 'kit-token' });
  fake.customer(stripeCustomer());
  for (let n = 1; n < CUSTOMERS; n++) {
    fake.customer(stripeCustomer({ id: `cus_extra_${String(n).padStart(3, '0')}`, email: `extra-${n}@example.com`, name: `Extra ${n}`, created: 1680000000 - n }));
  }
  fake.subscription(stripeSubscription());
  fake.invoice(stripeInvoice());
  fake.charge(stripeCharge({ customer: 'cus_NffrFeUfNV2Hib', payment_intent: 'pi_3MtwBwLkdIwHu7ix28a3tqPa' }));
  fake.invoicePayment(stripeInvoicePayment());
  console.log(`listening ${fake.url}`);
}

main().catch((error: unknown) => {
  console.error(error);
  process.exit(1);
});
