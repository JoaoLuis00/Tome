import { test, expect } from './fixtures';

test.describe('Catalysts CRUD (Exact + Fuzzy + Linking + Outcome)', () => {
  test('creates exact, quarter, and year catalysts, links/unlinks program & trial, logs outcome, and deletes', async ({
    page,
    api,
  }) => {
    await api.getDefaultPortfolio();
    const asset = await api.createAsset('CATA', { name: 'Catalyst Bio Inc.' });
    await api.addToDefaultWatchlist(asset.id);
    const program = await api.createProgram(asset.id, { name: 'CAT-101', stage: 'phase3' });
    const trial = await api.trackTrialOffline(asset.id, {
      nct_id: 'NCT06123456',
      brief_title: 'Phase 3 Study of CAT-101 in Solid Tumors',
      program_id: program.id,
      phase: 'PHASE3',
    });

    await page.goto('/');

    // Open CATA -> Research -> Catalysts.
    const rail = page.getByRole('complementary', { name: 'Watchlist and holdings' });
    await rail.getByRole('button', { name: /CATA/ }).first().click();
    await page
      .getByRole('tablist', { name: 'Ticker workspace mode' })
      .getByRole('tab', { name: 'Research' })
      .click();
    await page.getByRole('button', { name: /^Catalysts/ }).click();

    await expect(page.getByText(/Catalysts · CATA/)).toBeVisible();

    // 1) Exact date catalyst linked to program & trial.
    await page.getByRole('button', { name: '+ Add Catalyst' }).click();
    await page.getByLabel('Catalyst Title *').fill('PDUFA Decision for CAT-101');
    await page.getByLabel('Type').selectOption('pdufa');
    await page.getByLabel('Impact').selectOption('binary');
    await page.getByLabel('Date Precision').selectOption('exact');
    await page.getByLabel('Target Date').fill('2026-09-15');
    await page.getByLabel('Linked Program (Optional)').selectOption(program.id);
    await page.getByLabel('Linked Trial (Optional)').selectOption(trial.id);
    await page.getByRole('button', { name: 'Create Catalyst' }).click();

    await expect(page.getByText('PDUFA Decision for CAT-101').first()).toBeVisible();
    await expect(page.getByText('CAT-101', { exact: false }).first()).toBeVisible();
    await expect(page.getByText('NCT06123456').first()).toBeVisible();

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

    await expect(page.getByText('NCT06123456')).toHaveCount(0);

    // Log outcome ('hit') via inline select and verify persistence after reload.
    await page.getByLabel('Catalyst outcome').first().selectOption('hit');

    await page.reload();
    await rail.getByRole('button', { name: /CATA/ }).first().click();
    await page
      .getByRole('tablist', { name: 'Ticker workspace mode' })
      .getByRole('tab', { name: 'Research' })
      .click();
    await page.getByRole('button', { name: /^Catalysts/ }).click();

    await expect(page.getByLabel('Catalyst outcome').first()).toHaveValue('hit');

    // Delete all 3 catalysts cleanly.
    for (let i = 0; i < 3; i++) {
      page.once('dialog', (d) => d.accept());
      await page.getByRole('button', { name: 'Delete catalyst' }).first().click();
    }
    await expect(page.getByText('PDUFA Decision for CAT-101')).toHaveCount(0);
    await expect(page.getByText('Phase 2 Interim Readout')).toHaveCount(0);
    await expect(page.getByText('EU Commercial Launch')).toHaveCount(0);
  });
});
