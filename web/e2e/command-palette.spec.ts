import { test, expect } from './fixtures';

test.describe('Command Palette navigation', () => {
  test('opens via Ctrl+K, jumps to a ticker and Research Hub, and closes via Escape', async ({
    page,
    api,
  }) => {
    await api.getDefaultPortfolio();
    const ticker = api.uniqueTicker('CMDP');
    const asset = await api.createAsset(ticker, { name: 'Command Bio Corp.' });
    await api.addToDefaultWatchlist(asset.id);

    await page.goto('/');

    // Open Command Palette via keyboard shortcut.
    await page.keyboard.press('Control+k');
    const palette = page.getByRole('dialog', { name: 'Command palette' });
    await expect(palette).toBeVisible();

    const input = palette.getByRole('combobox');
    await input.fill(ticker);
    await expect(palette.getByRole('option', { name: new RegExp(ticker) }).first()).toBeVisible();
    await page.keyboard.press('Enter');

    await expect(palette).toBeHidden();
    await expect(
      page
        .getByRole('navigation', { name: 'Workspace navigation' })
        .getByRole('tab', { name: new RegExp(ticker) }),
    ).toHaveAttribute('aria-selected', 'true');
    await expect(
      page.getByRole('tablist', { name: 'Ticker workspace mode' }),
    ).toBeVisible();

    // Jump directly to Biotech Matrix via Command Palette.
    await page.keyboard.press('Control+k');
    await expect(palette).toBeVisible();
    await input.fill('Biotech Matrix');
    await expect(palette.getByRole('option', { name: /Biotech Matrix/ }).first()).toBeVisible();
    await page.keyboard.press('Enter');

    await expect(palette).toBeHidden();
    await expect(page.getByText('Biotech Runway & Dilution Matrix')).toBeVisible();

    // Open and dismiss cleanly with Escape.
    await page.keyboard.press('Control+k');
    await expect(palette).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(palette).toBeHidden();
  });
});
