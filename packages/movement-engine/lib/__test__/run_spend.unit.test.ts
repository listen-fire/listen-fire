// One priced call's meter: what a call that fails hands on of what it spent.

import { BudgetExhausted, PricedCallFailed } from '../run_cost';
import { reportRunCostLine, withSpendMeter } from '../run_spend';

const UNCAPPED = { remainingMicrodollars: null };

describe('withSpendMeter, for a call that fails', () => {
  it('hands on the failure itself with what the call spent before it failed', async () => {
    const failure = new Error('the reply was cut short');
    const thrown = await withSpendMeter(UNCAPPED, async () => {
      reportRunCostLine({ source: 'model:claude-sonnet-5', microdollars: 7 });
      throw failure;
    }).catch((error: unknown) => error);

    expect(thrown).toBeInstanceOf(PricedCallFailed);
    expect(thrown).toMatchObject({ failure, cost: [{ source: 'model:claude-sonnet-5', microdollars: 7 }], message: 'the reply was cut short' });
  });

  it('throws the failure as it is when the call spent nothing', async () => {
    const failure = new Error('the vendor is down');
    await expect(
      withSpendMeter(UNCAPPED, async () => {
        throw failure;
      }),
    ).rejects.toBe(failure);
  });

  it('answers a budget refusal with what the call spent, as before', async () => {
    const thrown = await withSpendMeter(UNCAPPED, async () => {
      reportRunCostLine({ source: 'model:claude-sonnet-5', microdollars: 7 });
      throw new BudgetExhausted([]);
    }).catch((error: unknown) => error);

    expect(thrown).toBeInstanceOf(BudgetExhausted);
    expect(thrown).toMatchObject({ cost: [{ source: 'model:claude-sonnet-5', microdollars: 7 }] });
  });
});
