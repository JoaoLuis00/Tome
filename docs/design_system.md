---
name: "Tome — Archival Desk"
description: "Dark Inkwell Slate and light Archival Folio investment portfolio and biotech research workstation with Noto Serif editorial figures, Commissioner UI, and tabular Source Code Pro financial data."
---

# Tome Design System — Archival Desk

## Overview

Tome is a personal, self-hosted investment portfolio and biotech research workstation built around an **Archival Desk / Precision Ledger** aesthetic. Inspired by the Financial Times, Koyfin, and Linear, it pairs calm editorial authority with institutional-grade data density. Rather than wrapping every widget in nested borders, Tome separates information through tonal slate tiers, disciplined hairline dividers, and razor-sharp typographic hierarchy.

## Colors

The dark **Inkwell Slate** palette anchors the workspace in a deep `#11151b` canvas with `#171c24` analytical surfaces, avoiding pure `#000000` to prevent text halation. Cobalt `#689ef5` marks active navigation, primary focus, and benchmark lines; `#28b899` and `#e35d5b` are reserved strictly for positive and negative financial/clinical status (with `#e09f5a` amber for watch/caution tiers). The companion **Archival Folio** light theme pairs cool mineral rag paper (`#f4f5f3`) and crisp `#ffffff` surfaces with `#141921` ink, `#1d4e9e` Prussian blue accent, `#127862` gain, `#b56928` watch, and `#ba3636` loss.

```yaml
colors:
  canvas: "#11151b"
  surface: "#171c24"
  on-surface: "#eef0f9"
  surface-container-low: "#131820"
  surface-container: "#171c24"
  surface-container-high: "#1e242e"
  surface-container-highest: "#262d3a"
  on-surface-variant: "#8d9199"
  on-surface-muted: "#656a74"
  outline: "#2c323d"
  outline-variant: "#1f252f"
  primary: "#689ef5"
  on-primary: "#081426"
  primary-container: "#1b2b42"
  on-primary-container: "#aac7ff"
  gain: "#28b899"
  on-gain: "#041f19"
  gain-container: "#132c29"
  on-gain-container: "#5ce0c0"
  loss: "#e35d5b"
  on-loss: "#290707"
  loss-container: "#2e1b1e"
  on-loss-container: "#ff9b99"
  cta: "#eef0f9"
  on-cta: "#11151b"
  chart-cobalt: "#689ef5"
  chart-emerald: "#28b899"
  chart-violet: "#9b7ff5"
  chart-amber: "#e09f5a"
  chart-teal: "#38a3b8"
  chart-ochre: "#b89f48"
  light:
    canvas: "#f4f5f3"
    surface: "#ffffff"
    on-surface: "#141921"
    surface-container-low: "#eceee9"
    surface-container: "#ffffff"
    surface-container-high: "#e4e6e0"
    surface-container-highest: "#d8dbd3"
    on-surface-variant: "#545b66"
    outline: "#c9cdc4"
    outline-variant: "#dfe2dc"
    primary: "#1d4e9e"
    on-primary: "#ffffff"
    primary-container: "#e3eaf6"
    on-primary-container: "#13356d"
    gain: "#127862"
    on-gain: "#ffffff"
    gain-container: "#dff2ec"
    on-gain-container: "#0d5747"
    loss: "#ba3636"
    on-loss: "#ffffff"
    loss-container: "#f8e4e4"
    on-loss-container: "#8a2222"
    cta: "#141921"
    on-cta: "#ffffff"
    chart-cobalt: "#1d4e9e"
    chart-emerald: "#127862"
    chart-violet: "#6b4cc2"
    chart-amber: "#b56928"
    chart-teal: "#1b788a"
    chart-ochre: "#8c7426"
```

## Typography

A softer, high-legibility three-font system balances calm editorial warmth with effortless tabular scanning: **Noto Serif** brings gentle transitional curves to hero portfolio totals and section titles, **Commissioner** provides open-counter humanist clarity for all interface chrome and labels, and **Source Code Pro** with tabular numerals (`tnum`) aligns every price, share count, and percentage cleanly without harshness.

```yaml
typography:
  display-hero:
    fontFamily: "Noto Serif"
    fontSize: 40px
    fontWeight: 500
    lineHeight: 44px
    letterSpacing: -0.5px
    fontFeature: '"tnum" 1, "lnum" 1'
  display-hero-mobile:
    fontFamily: "Noto Serif"
    fontSize: 28px
    fontWeight: 500
    lineHeight: 32px
    letterSpacing: -0.25px
    fontFeature: '"tnum" 1, "lnum" 1'
  headline-lg:
    fontFamily: "Noto Serif"
    fontSize: 22px
    fontWeight: 500
    lineHeight: 28px
    letterSpacing: -0.2px
  headline-sm:
    fontFamily: "Commissioner"
    fontSize: 15px
    fontWeight: 600
    lineHeight: 20px
    letterSpacing: -0.1px
  title-md:
    fontFamily: "Commissioner"
    fontSize: 14px
    fontWeight: 500
    lineHeight: 20px
  title-sm:
    fontFamily: "Commissioner"
    fontSize: 13px
    fontWeight: 500
    lineHeight: 18px
  body-md:
    fontFamily: "Commissioner"
    fontSize: 13px
    fontWeight: 400
    lineHeight: 18px
  body-sm:
    fontFamily: "Commissioner"
    fontSize: 12px
    fontWeight: 400
    lineHeight: 16px
  label-lg:
    fontFamily: "Commissioner"
    fontSize: 12px
    fontWeight: 500
    lineHeight: 16px
    letterSpacing: 0.1px
  label-md:
    fontFamily: "Commissioner"
    fontSize: 11px
    fontWeight: 500
    lineHeight: 14px
    letterSpacing: 0.3px
  label-sm:
    fontFamily: "Commissioner"
    fontSize: 10px
    fontWeight: 500
    lineHeight: 12px
    letterSpacing: 0.4px
  mono-lg:
    fontFamily: "Source Code Pro"
    fontSize: 18px
    fontWeight: 500
    lineHeight: 24px
    fontFeature: '"tnum" 1'
  mono-md:
    fontFamily: "Source Code Pro"
    fontSize: 13px
    fontWeight: 500
    lineHeight: 18px
    fontFeature: '"tnum" 1'
  mono-sm:
    fontFamily: "Source Code Pro"
    fontSize: 12px
    fontWeight: 400
    lineHeight: 16px
    fontFeature: '"tnum" 1'
  mono-xs:
    fontFamily: "Source Code Pro"
    fontSize: 11px
    fontWeight: 400
    lineHeight: 14px
    fontFeature: '"tnum" 1'
```

## Layout & Spacing

Desktop-first workstation grid targeting `1440×900` with zero wasted viewport height. A fixed `48px` top command bar spans full width; below it, a persistent `232px` left Watchlist rail sits alongside the main workspace column (`1fr`). Content panes use a compact `4px` base grid so high-density financial tables and charts remain scannable without feeling cramped.

```yaml
spacing:
  gutter-xs: 4px
  gutter-sm: 8px
  gutter-md: 12px
  gutter-lg: 16px
  gutter-xl: 24px
  section: 20px
  page-margin: 20px
```

## Elevation & Depth

Tome eliminates "box-inside-box" border clutter. Primary regions—TopBar, Watchlist rail, KPI strip, Equity/Allocation split, and Holdings ledger—are separated by a single tonal step (`#11151b` canvas vs. `#171c24` surface) and `1px` hairline dividers (`outline-variant` `#1f252f`). Utility icon buttons, secondary toolbar actions, filter chip strips, and inline table actions remain borderless at rest and reveal a subtle `surface-container-high` fill on hover (or `primary-container` / `on-primary-container` when selected). No drop shadows or backdrop blurs are used except subtle elevation on floating modals and popovers.

## Shapes

Sharp, architectural precision with minimal corner rounding so data tables, ledger rows, and chart containers feel crisp and institutional.

```yaml
rounded:
  none: 0px
  sm: 4px
  DEFAULT: 6px
  md: 8px
  lg: 10px
  full: 9999px
```

## Motion & Micro-interaction

Fast, quiet state transitions (`100ms` ease-out) for row hover highlights, tab underline indicators, and segmented control toggles. Nothing bounces, pulses unnecessarily, or animates layout geometry.

```yaml
motion:
  state-change:
    duration: 100ms
    delay: 0ms
    timingFunction: ease-out
  surface-enter:
    duration: 160ms
    delay: 0ms
    timingFunction: cubic-bezier(0.2, 0, 0, 1)
```

## Voice & Content Strategy

Clinical, concise financial terminology in sentence case (`Cost basis`, `Unrealized P&L`, `Net dividends`, `Log trade`). Currency symbols match the asset's native trading currency (`$`, `€`), with USD conversion shown as a secondary muted sub-line where applicable. Percentages always include an explicit `+` or `-` sign.

## Implementation Landmarks

- **Tokens**: `web/src/styles/tokens.css` defines all dark (`Inkwell Slate`) and light (`Archival Folio`) CSS custom properties, typography stacks, spacing scale, motion curves, and `color-scheme`.
- **Archival overrides**: `web/src/styles/archival.css` enforces the de-boxed layout, hairline dividers, borderless rest controls (`.btn-ghost`, `.icon-btn`, `.chip-btn`, `.ind-chip`, `.tf-btn`), and themed form controls (`input[type='checkbox']`, `.input`).
- **Control rules for new UI**:
  - Use `.btn.btn-primary` strictly for the single primary CTA per toolbar/modal; use `.btn.btn-ghost` for secondary inline/toolbar actions so they stay borderless with no background at rest.
  - Use `.chip-bar` + `.chip-btn` (`.active` = `var(--accent-container)` / `var(--on-accent-container)`, inactive = transparent + no border) for category/status filter strips.
  - Never leave unstyled native bright-white checkboxes or box-inside-box borders on dark surfaces; rely on semantic design tokens in `tokens.css` so both dark and light themes work automatically.
