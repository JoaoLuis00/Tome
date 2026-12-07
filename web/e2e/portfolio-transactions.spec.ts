import { test, expect } from './fixtures';

test.describe('Portfolio & Transactions lifecycle', () => {
  test('logs a buy trade, updates holdings & allocation, and deletes the transaction', async ({
    page,
    request,
  }) => {
    const createPortfolio = await request.post('/api/portfolios', {
      data: { name: 'E2E Portfolio', base_currency: 'USD' },
    });
    expect(createPortfolio.ok()).toBe(true);
    const portfolio = (await createPortfolio.json()) as { id: string; name: string };

    await page.goto('/');

    // Switch to the isolated test portfolio.
    const switcher = page.getByLabel('Active portfolio');
    await expect(switcher).toBeVisible();
    await switcher.selectOption(portfolio.id);

    await expect(page.getByRole('heading', { name: 'No open positions in E2E Portfolio' })).toBeVisible();

    // Open Trade Modal and log a buy for a brand-new ticker (resolved via mock provider).
    await page.getByRole('button', { name: 'Log trade' }).first().click();
    const dialog = page.getByRole('dialog', { name: 'Log transaction' });
    await expect(dialog).toBeVisible();

    await dialog.getByLabel('Ticker / Yahoo symbol').fill('ACME');
    await dialog.getByLabel('Shares').fill('10');
    await dialog.getByLabel(/^Price/).fill('50');
    await dialog.getByLabel('Date').fill('2026-01-15');
    await dialog.getByLabel('Notes (optional)').fill('E2E initial entry');
    await dialog.getByRole('button', { name: 'Log buy' }).click();

    await expect(dialog).toBeHidden();

    // Verify holdings row and 100% allocation appear in Overview.
    const acmeRow = page.getByRole('row', { name: /ACME/ });
    await expect(acmeRow).toBeVisible();
    await expect(acmeRow).toContainText('10');
    await expect(acmeRow).toContainText('100.0%');

    // Switch to Ledger tab and delete the transaction.
    await page.getByRole('tab', { name: 'Ledger' }).click();
    await expect(page.getByRole('heading', { name: 'Transaction ledger' })).toBeVisible();

    const txRow = page.getByRole('row', { name: /ACME/ });
    await expect(txRow).toContainText('E2E initial entry');
    await txRow.getByRole('button', { name: 'Delete transaction' }).click();
    await txRow.getByRole('button', { name: 'Delete', exact: true }).click();

    await expect(page.getByRole('row', { name: /ACME/ })).toHaveCount(0);

    // Return to Overview and verify portfolio is empty again.
    await page.getByRole('tab', { name: 'Overview' }).click();
    await expect(page.getByRole('heading', { name: 'No open positions in E2E Portfolio' })).toBeVisible();
  });
});
