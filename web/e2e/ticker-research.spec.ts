import { test, expect } from './fixtures';

test.describe('Ticker Chart & Research Foundation', () => {
  test('renders chart cleanly, switches to Research mode, and persists Thesis & Journal', async ({
    page,
    api,
  }) => {
    await api.getDefaultPortfolio();
    const ticker = api.uniqueTicker('BCTX');
    const asset = await api.createAsset(ticker, { name: 'BioCortex Therapeutics' });
    await api.addToDefaultWatchlist(asset.id);

    await page.goto('/');

    // Open ticker from the watchlist rail.
    const rail = page.getByRole('complementary', { name: 'Watchlist and holdings' });
    await rail.getByRole('button', { name: new RegExp(ticker) }).first().click();

    // Verify Chart mode renders a lightweight-charts canvas with non-zero dimensions.
    const modeTabs = page.getByRole('tablist', { name: 'Ticker workspace mode' });
    await expect(modeTabs.getByRole('tab', { name: 'Chart' })).toHaveAttribute('aria-selected', 'true');

    const canvas = page.locator('canvas').first();
    await expect(canvas).toBeVisible();
    await expect
      .poll(async () => {
        const box = await canvas.boundingBox();
        return Boolean(box && box.width > 100 && box.height > 100);
      })
      .toBe(true);

    // Exercise chart range and indicator controls and wait for 3M history to settle.
    const range3mBtn = page.getByRole('group', { name: 'Chart range' }).getByRole('button', { name: '3M' });
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes(`/api/assets/${asset.id}/history`) &&
          res.url().includes('range=3m') &&
          res.status() === 200,
      ),
      range3mBtn.click(),
    ]);
    await expect(range3mBtn).toHaveClass(/\bactive\b/);

    const ema20Btn = page.getByRole('button', { name: 'EMA 20' });
    await expect(ema20Btn).toHaveClass(/\bon\b/);
    await ema20Btn.click();
    await expect(ema20Btn).not.toHaveClass(/\bon\b/);

    // Switch to Research mode.
    await modeTabs.getByRole('tab', { name: 'Research' }).click();
    await expect(page.getByText(`Living Thesis · ${ticker}`)).toBeVisible();

    // Edit and save Living Thesis, awaiting the PUT response & confirmation.
    await page.getByLabel('Stance').selectOption('bullish');
    await page.getByLabel('Conviction').selectOption('high');
    await page.getByLabel(/Personal Fair Value/).fill('95.00');
    await page
      .getByPlaceholder(/Write your living investment thesis in Markdown/i)
      .fill('## Core Thesis\nLead oncology program readout expected in Q3.');
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.request().method() === 'PUT' &&
          res.url().endsWith(`/api/assets/${asset.id}/thesis`) &&
          res.status() === 200,
      ),
      page.getByRole('button', { name: 'Save', exact: true }).click(),
    ]);
    await expect(page.getByText('Saved', { exact: true })).toBeVisible();

    // Log a dated Research Journal entry.
    await page.getByRole('button', { name: '+ Log Entry' }).click();
    await page.getByLabel('Date').fill('2026-02-10');
    await page.getByLabel('Category', { exact: true }).selectOption('trial_data');
    await page.getByLabel('Title').fill('Phase 2b readout takeaways');
    await page
      .getByPlaceholder(/Markdown details, quotes from call, key figures/i)
      .fill('Primary endpoint met with clean safety profile.');
    await page.getByRole('button', { name: 'Save Entry' }).click();

    await expect(page.getByText('Phase 2b readout takeaways')).toBeVisible();

    // Reload and verify Living Thesis & Journal persisted in SQLite.
    await page.reload();
    await rail.getByRole('button', { name: new RegExp(ticker) }).first().click();
    await page
      .getByRole('tablist', { name: 'Ticker workspace mode' })
      .getByRole('tab', { name: 'Research' })
      .click();

    await expect(page.getByLabel('Stance')).toHaveValue('bullish');
    await expect(page.getByLabel('Conviction')).toHaveValue('high');
    await expect(page.getByLabel(/Personal Fair Value/)).toHaveValue('95.00');
    await expect(
      page.getByPlaceholder(/Write your living investment thesis in Markdown/i),
    ).toHaveValue(/Lead oncology program readout/);
    await expect(page.getByText('Phase 2b readout takeaways')).toBeVisible();

    // Delete the journal entry via inline confirmation.
    await page.getByTitle('Delete entry').first().click();
    await page.getByRole('button', { name: 'Delete', exact: true }).click();
    await expect(page.getByText('Phase 2b readout takeaways')).toHaveCount(0);
  });
});
