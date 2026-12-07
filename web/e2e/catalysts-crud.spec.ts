import { test, expect } from './fixtures';

test.describe('Catalysts CRUD (Exact + Fuzzy + Linking + Outcome)', () => {
  test('creates exact, quarter, and year catalysts, links/unlinks program & trial, logs outcome, and deletes', async ({
    page,
    api,
  }) => {
    await api.getDefaultPortfolio();
    const ticker = api.uniqueTicker('CATA');
    const nctId = api.uniqueNctId('06123456');
    const asset = await api.createAsset(ticker, { name: 'Catalyst Bio Inc.' });
    await api.addToDefaultWatchlist(asset.id);
    const program = await api.createProgram(asset.id, { name: 'PROG-101', stage: 'phase3' });
    const trial = await api.trackTrialOffline(asset.id, {
      nct_id: nctId,
      brief_title: 'Phase 3 Study of PROG-101 in Solid Tumors',
      program_id: program.id,
      phase: 'PHASE3',
    });

    await page.goto('/');

    // Open ticker -> Research -> Catalysts.
    const rail = page.getByRole('complementary', { name: 'Watchlist and holdings' });
    await rail.getByRole('button', { name: new RegExp(ticker) }).first().click();
    await page
      .getByRole('tablist', { name: 'Ticker workspace mode' })
      .getByRole('tab', { name: 'Research' })
      .click();
    await page.getByRole('button', { name: /^Catalysts/ }).click();

    await expect(page.getByText(new RegExp(`Catalysts · ${ticker}`))).toBeVisible();

    // 1) Exact date catalyst linked to program & trial (title distinct from program name).
    await page.getByRole('button', { name: '+ Add Catalyst' }).click();
    await page.getByLabel('Catalyst Title *').fill('PDUFA Decision for Lead Asset');
    await page.getByLabel('Type').selectOption('pdufa');
    await page.getByLabel('Impact').selectOption('binary');
    await page.getByLabel('Date Precision').selectOption('exact');
    await page.getByLabel('Target Date').fill('2026-09-15');
    await page.getByLabel('Linked Program (Optional)').selectOption(program.id);
    await page.getByLabel('Linked Trial (Optional)').selectOption(trial.id);
    await page.getByRole('button', { name: 'Create Catalyst' }).click();

    await expect(page.getByText('PDUFA Decision for Lead Asset').first()).toBeVisible();
    await expect(page.getByText('PROG-101', { exact: false }).first()).toBeVisible();
    await expect(page.getByText(nctId).first()).toBeVisible();

    // 2) Quarter fuzzy catalyst (Q3 2026).
    await page.getByRole('button', { name: '+ Add Catalyst' }).click();
    await page.getByLabel('Catalyst Title *').fill('Phase 2 Interim Readout');
    await page.getByLabel('Date Precision').selectOption('quarter');
    await page.getByLabel(/^Quarter/).selectOption('Q3');
    await page.getByLabel(/^Year/).fill('2026');
    await page.getByRole('button', { name: 'Create Catalyst' }).click();

    await expect(page.getByText('Phase 2 Interim Readout').first()).toBeVisible();
    await expect(page.getByText('Q3 2026').first()).toBeVisible();

    // 3) Year fuzzy catalyst (2027).
    await page.getByRole('button', { name: '+ Add Catalyst' }).click();
    await page.getByLabel('Catalyst Title *').fill('EU Commercial Launch');
    await page.getByLabel('Date Precision').selectOption('year');
    await page.getByLabel(/^Year/).fill('2027');
    await page.getByRole('button', { name: 'Create Catalyst' }).click();

    await expect(page.getByText('EU Commercial Launch').first()).toBeVisible();
    await expect(page.getByText('2027', { exact: true }).first()).toBeVisible();

    // Edit the first catalyst to unlink program & trial (null PATCH round-trip).
    await page.getByRole('button', { name: 'Edit', exact: true }).first().click();
    await page.getByLabel('Linked Program (Optional)').selectOption('');
    await page.getByLabel('Linked Trial (Optional)').selectOption('');
    await page.getByRole('button', { name: 'Save Catalyst' }).click();

    await expect(page.getByText('PROG-101')).toHaveCount(0);
    await expect(page.getByText(nctId)).toHaveCount(0);

    // Log outcome ('hit') via inline select and await PATCH before reload.
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.request().method() === 'PATCH' &&
          res.url().includes('/api/catalysts/') &&
          res.status() === 200,
      ),
      page.getByLabel('Catalyst outcome').first().selectOption('hit'),
    ]);

    await page.reload();
    await rail.getByRole('button', { name: new RegExp(ticker) }).first().click();
    await page
      .getByRole('tablist', { name: 'Ticker workspace mode' })
      .getByRole('tab', { name: 'Research' })
      .click();
    await page.getByRole('button', { name: /^Catalysts/ }).click();

    await expect(page.getByLabel('Catalyst outcome').first()).toHaveValue('hit');

    // Verify program & trial unlinking persisted in SQLite.
    await page.getByRole('button', { name: 'Edit', exact: true }).first().click();
    await expect(page.getByLabel('Linked Program (Optional)')).toHaveValue('');
    await expect(page.getByLabel('Linked Trial (Optional)')).toHaveValue('');
    await page.getByRole('button', { name: 'Cancel', exact: true }).click();

    // Delete all 3 catalysts cleanly, awaiting each DELETE response & row removal.
    const deleteButtons = page.getByRole('button', { name: 'Delete catalyst' });
    await expect(deleteButtons).toHaveCount(3);
    for (let remaining = 2; remaining >= 0; remaining--) {
      page.once('dialog', (d) => d.accept());
      await Promise.all([
        page.waitForResponse(
          (res) =>
            res.request().method() === 'DELETE' &&
            res.url().includes('/api/catalysts/') &&
            res.status() === 204,
        ),
        deleteButtons.first().click(),
      ]);
      await expect(deleteButtons).toHaveCount(remaining);
    }
    await expect(page.getByText('PDUFA Decision for Lead Asset')).toHaveCount(0);
    await expect(page.getByText('Phase 2 Interim Readout')).toHaveCount(0);
    await expect(page.getByText('EU Commercial Launch')).toHaveCount(0);
  });
});
