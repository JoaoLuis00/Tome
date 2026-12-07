import { test, expect } from './fixtures';

test.describe('Drug Pipeline CRUD & Null-Clearing Validation', () => {
  test('creates a drug program, clears optional numeric fields via PATCH null, verifies — placeholders, and deletes', async ({
    page,
    api,
  }) => {
    await api.getDefaultPortfolio();
    const ticker = api.uniqueTicker('PIPE');
    const asset = await api.createAsset(ticker, { name: 'Pipeline Bio Corp.' });
    await api.addToDefaultWatchlist(asset.id);

    await page.goto('/');

    // Open ticker -> Research -> Pipeline & Trials.
    const rail = page.getByRole('complementary', { name: 'Watchlist and holdings' });
    await rail.getByRole('button', { name: new RegExp(ticker) }).first().click();
    await page
      .getByRole('tablist', { name: 'Ticker workspace mode' })
      .getByRole('tab', { name: 'Research' })
      .click();
    await page.getByRole('button', { name: /Pipeline & Trials/ }).click();

    await expect(page.getByText(`Pipeline Valuation (rNPV-lite vs EV) · ${ticker}`)).toBeVisible();

    // Empty valuation KPIs must display '—' (never '$0').
    // Anchor from the exact KPI label to its direct KPI card parent.
    const riskAdjKpi = page.getByText('Risk-Adj. Peak Sales', { exact: true }).locator('..');
    const estPipelineKpi = page.getByText('Est. Pipeline Value', { exact: true }).locator('..');
    await expect(riskAdjKpi).toContainText('—');
    await expect(riskAdjKpi).not.toContainText('$0');
    await expect(estPipelineKpi).toContainText('—');
    await expect(estPipelineKpi).not.toContainText('$0');

    // Create a drug program with full numeric rNPV inputs.
    await page.getByRole('button', { name: '+ Add Program' }).click();
    await page.getByLabel('Program Name *').fill('VK-2735');
    await page.getByLabel('Stage').selectOption('phase2');
    await page.getByLabel('Modality').selectOption('peptide');
    await page.getByLabel('Indication').fill('Obesity / MASH');
    await page.getByLabel('Peak Sales ($M USD)').fill('4000');
    await page.getByLabel('PoS (0–100%)').fill('45');
    await page.getByLabel('Ownership %').fill('100');
    await page.getByLabel('Peak Sales Multiple (×)').fill('3.0');
    await page.getByRole('button', { name: 'Create Program' }).click();

    await expect(page.getByText('VK-2735', { exact: true })).toBeVisible();
    // 4000M * 45% = $1.80B risk-adj peak sales; * 3.0x = $5.40B est pipeline value.
    await expect(riskAdjKpi).toContainText('$1.80B');
    await expect(estPipelineKpi).toContainText('$5.40B');

    // Edit program and clear optional numeric fields (PATCH explicit null round-trip).
    await page.getByRole('button', { name: 'Edit', exact: true }).first().click();
    await page.getByLabel('Peak Sales ($M USD)').fill('');
    await page.getByLabel('PoS (0–100%)').fill('');
    await page.getByRole('button', { name: 'Save Changes' }).click();

    await expect(riskAdjKpi).toContainText('—');
    await expect(riskAdjKpi).not.toContainText('$0');
    await expect(estPipelineKpi).toContainText('—');
    await expect(estPipelineKpi).not.toContainText('$0');

    // Reload to verify null-cleared fields persisted in SQLite.
    await page.reload();
    await rail.getByRole('button', { name: new RegExp(ticker) }).first().click();
    await page
      .getByRole('tablist', { name: 'Ticker workspace mode' })
      .getByRole('tab', { name: 'Research' })
      .click();
    await page.getByRole('button', { name: /Pipeline & Trials/ }).click();

    await expect(page.getByText('VK-2735', { exact: true })).toBeVisible();
    await expect(riskAdjKpi).toContainText('—');
    await expect(riskAdjKpi).not.toContainText('$0');
    await expect(estPipelineKpi).toContainText('—');
    await expect(estPipelineKpi).not.toContainText('$0');

    // Delete the program (accept native confirmation dialog).
    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'Delete program' }).first().click();
    await expect(page.getByText('VK-2735', { exact: true })).toHaveCount(0);
  });
});
