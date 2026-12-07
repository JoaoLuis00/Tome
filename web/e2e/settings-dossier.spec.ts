import { test, expect } from './fixtures';

test.describe('Settings, Alert Policy Matrix & Dossier Export', () => {
  test('persists Settings & Alert Policy Matrix and serves MD & JSON research dossiers', async ({
    page,
    api,
    request,
  }) => {
    await api.getDefaultPortfolio();
    const ticker = api.uniqueTicker('DOSS');
    const asset = await api.createAsset(ticker, { name: 'Dossier Pharma Inc.' });
    await api.addToDefaultWatchlist(asset.id);
    await api.saveThesis(asset.id, {
      stance: 'bullish',
      conviction: 'high',
      fair_value: '120.00',
      body_md: 'Dossier verification thesis body.',
    });

    await page.goto('/');

    // Open Settings modal and update Data Sources + Alert Policy Matrix.
    await page.getByRole('button', { name: 'Settings' }).click();
    const dialog = page.getByRole('dialog', { name: 'Research Settings' });
    await expect(dialog).toBeVisible();

    await dialog.getByLabel('SEC EDGAR User-Agent').fill('TomeE2E qa@example.com');

    const sectionTabs = dialog.getByRole('tablist', { name: 'Settings Sections' });
    await sectionTabs.getByRole('tab', { name: 'Alerts & Schedule' }).click();

    const heldDilution = dialog.getByLabel('Held mode for sec_dilution');
    const watchCatalyst = dialog.getByLabel('Watchlist mode for catalyst_upcoming');
    await heldDilution.selectOption('instant_push');
    await watchCatalyst.selectOption('weekly_digest');

    await dialog.getByRole('button', { name: 'Save Settings & Policies' }).click();
    await expect(dialog).toBeHidden();

    // Reload and verify Settings & Alert Policy Matrix persisted.
    await page.reload();
    await page.getByRole('button', { name: 'Settings' }).click();
    await expect(dialog).toBeVisible();
    await expect(dialog.getByLabel('SEC EDGAR User-Agent')).toHaveValue('TomeE2E qa@example.com');

    await dialog
      .getByRole('tablist', { name: 'Settings Sections' })
      .getByRole('tab', { name: 'Alerts & Schedule' })
      .click();
    await expect(dialog.getByLabel('Held mode for sec_dilution')).toHaveValue('instant_push');
    await expect(dialog.getByLabel('Watchlist mode for catalyst_upcoming')).toHaveValue(
      'weekly_digest',
    );
    await dialog.getByRole('button', { name: 'Close', exact: true }).last().click();
    await expect(dialog).toBeHidden();

    // Open ticker and verify Markdown & JSON dossier export links.
    const rail = page.getByRole('complementary', { name: 'Watchlist and holdings' });
    await rail.getByRole('button', { name: new RegExp(ticker) }).first().click();

    const mdLink = page.getByRole('link', { name: 'MD', exact: true });
    const jsonLink = page.getByRole('link', { name: 'JSON', exact: true });
    await expect(mdLink).toBeVisible();
    await expect(jsonLink).toBeVisible();

    const mdHref = await mdLink.getAttribute('href');
    const jsonHref = await jsonLink.getAttribute('href');
    expect(mdHref).toContain('/dossier?format=md');
    expect(jsonHref).toContain('/dossier?format=json');

    const mdRes = await request.get(mdHref!);
    expect(mdRes.ok()).toBe(true);
    const mdText = await mdRes.text();
    expect(mdText).toContain(ticker);
    expect(mdText).toContain('Dossier verification thesis body.');

    const jsonRes = await request.get(jsonHref!);
    expect(jsonRes.ok()).toBe(true);
    const jsonBody = (await jsonRes.json()) as {
      asset: { ticker: string };
      thesis: { body_md: string } | null;
    };
    expect(jsonBody.asset.ticker).toBe(ticker);
    expect(jsonBody.thesis?.body_md).toContain('Dossier verification thesis body.');
  });
});
