import { test, expect } from './fixtures';

test.describe('Research Hub views & Dark/Light themes', () => {
  test('loads all Research Hub tabs cleanly in both dark and light themes', async ({
    page,
    api,
  }) => {
    const portfolio = await api.getDefaultPortfolio();
    const ticker = api.uniqueTicker('HUBX');
    const catalystTitle = api.uniqueName('HUBX Phase 3 Topline');
    const asset = await api.createAsset(ticker, { name: 'HubX Genomics Inc.' });
    await api.addToDefaultWatchlist(asset.id);
    await api.createBuy(portfolio.id, {
      asset_id: asset.id,
      quantity: '25',
      price: '42.00',
      date: '2026-01-20',
    });
    await api.saveThesis(asset.id, {
      stance: 'bullish',
      conviction: 'medium',
      fair_value: '75.00',
      body_md: 'Platform genomics optionality.',
    });
    await api.createCatalyst(asset.id, {
      title: catalystTitle,
      date_precision: 'quarter',
      date_label: 'Q4 2026',
      sort_date: '2026-12-31',
    });

    await page.goto('/');

    // Open Research Hub tab.
    await page.getByRole('tab', { name: /Research Hub/ }).click();
    await expect(page.getByRole('heading', { name: 'Research Hub' })).toBeVisible();

    const hubTabs = page.getByRole('tablist', { name: 'Research Hub sections' });

    const verifyHubViews = async () => {
      // 1) Biotech Matrix
      await hubTabs.getByRole('tab', { name: /Biotech Matrix/ }).click();
      await expect(page.getByText('Biotech Runway & Dilution Matrix')).toBeVisible();
      await expect(page.getByText(ticker).first()).toBeVisible();

      // 1b) Targets & Pathways Hub
      await hubTabs.getByRole('tab', { name: /Targets & Pathways/ }).click();
      await expect(page.getByText('Tracked Targets')).toBeVisible();

      // 2) Catalyst Calendar (Timeline + Month Grid)
      await hubTabs.getByRole('tab', { name: /Catalyst Calendar/ }).click();
      await expect(page.getByText(/Cross-Portfolio Catalyst Calendar/)).toBeVisible();
      await expect(page.getByText(catalystTitle)).toBeVisible();

      const layoutTabs = page.getByRole('tablist', { name: 'Calendar Layout' });
      await layoutTabs.getByRole('tab', { name: 'Month Grid' }).click();
      await expect(page.getByRole('button', { name: 'Today' })).toBeVisible();
      await layoutTabs.getByRole('tab', { name: 'Timeline' }).click();

      // 3) Hedge Funds (13F)
      await hubTabs.getByRole('tab', { name: /Hedge Funds \(13F\)/ }).click();
      await expect(page.getByText('Specialist Hedge Funds (SEC 13F-HR)')).toBeVisible();
      const fundTabs = page.getByRole('tablist', { name: 'Hedge Fund Views' });
      await fundTabs.getByRole('tab', { name: 'Smart Money Consensus' }).click();
      await fundTabs.getByRole('tab', { name: /Tracked Funds/ }).click();
      await fundTabs.getByRole('tab', { name: 'Fund Quarter View' }).click();

      // 4) Alerts Inbox + Weekly Digest preview
      await hubTabs.getByRole('tab', { name: /Alerts/ }).click();
      await expect(page.getByText(/Alerts Inbox/)).toBeVisible();
      await page.getByRole('button', { name: 'Weekly Digest' }).click();
      await expect(page.getByText(/Weekly Digest Preview/)).toBeVisible();
      await page.getByRole('button', { name: 'Hide Digest' }).click();

      // 5) Theses & Coverage
      await hubTabs.getByRole('tab', { name: /Theses & Coverage/ }).click();
      await expect(page.getByText('Active Research Coverage & Theses')).toBeVisible();
      await expect(page.getByText(ticker).first()).toBeVisible();
    };

    // Pass 1: Initial theme ('dark' or 'light')
    const html = page.locator('html');
    const initialTheme = await html.getAttribute('data-theme');
    expect(['dark', 'light']).toContain(initialTheme);
    await verifyHubViews();

    // Toggle theme (dark <-> light) and verify all Hub views again.
    const expectedTheme = initialTheme === 'dark' ? 'light' : 'dark';
    await page.getByRole('button', { name: 'Toggle color theme' }).click();
    await expect(html).toHaveAttribute('data-theme', expectedTheme);
    await verifyHubViews();
  });
});
