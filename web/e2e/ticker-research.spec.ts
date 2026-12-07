import { test, expect } from './fixtures';

test.describe('Ticker Chart & Research Foundation', () => {
  test('renders chart cleanly, switches to Research mode, and persists Thesis & Journal', async ({
    page,
    api,
  }) => {
    await api.getDefaultPortfolio();
    const asset = await api.createAsset('BCTX', { name: 'BioCortex Therapeutics' });
    await api.addToDefaultWatchlist(asset.id);

    await page.goto('/');

    // Open BCTX from the watchlist rail.
    const rail = page.getByRole('complementary', { name: 'Watchlist and holdings' });
    await rail.getByRole('button', { name: /BCTX/ }).first().click();

    // Verify Chart mode renders a lightweight-charts canvas with non-zero dimensions.
    const modeTabs = page.getByRole('tablist', { name: 'Ticker workspace mode' });
    await expect(modeTabs.getByRole('tab', { name: 'Chart' })).toHaveAttribute('aria-selected', 'true');

    const canvas = page.locator('canvas').first();
    await expect(canvas).toBeVisible();
    const box = await canvas.boundingBox();
    expect(box && box.width > 100 && box.height > 100).toBe(true);

    // Exercise chart range and indicator controls without errors.
    await page.getByRole('group', { name: 'Chart range' }).getByRole('button', { name: '3M' }).click();
    await page.getByRole('button', { name: 'EMA 20' }).click();

    // Switch to Research mode.
    await modeTabs.getByRole('tab', { name: 'Research' }).click();
    await expect(page.getByText('Living Thesis · BCTX')).toBeVisible();

    // Edit and save Living Thesis.
    await page.getByLabel('Stance').selectOption('bullish');
    await page.getByLabel('Conviction').selectOption('high');
    await page.getByLabel(/Personal Fair Value/).fill('95.00');
    await page
      .getByPlaceholder(/Write your living investment thesis in Markdown/i)
      .fill('## Core Thesis\nLead oncology program readout expected in Q3.');
    await page.getByRole('button', { name: 'Save', exact: true }).click();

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
    await rail.getByRole('button', { name: /BCTX/ }).first().click();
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
