import type { Asset, Currency } from './types';

export function currencySymbol(currency: Currency | string): string {
  switch (currency) {
    case 'USD':
      return '$';
    case 'EUR':
      return '€';
    case 'GBP':
      return '£';
    case 'CHF':
      return 'CHF ';
    case 'JPY':
      return '¥';
    default:
      return `${currency} `;
  }
}

export function assetSymbol(asset: Pick<Asset, 'ticker' | 'yahoo_symbol'>): string {
  return asset.yahoo_symbol || asset.ticker;
}

export function num(value: string | number | null | undefined): number {
  if (value === null || value === undefined || value === '') return 0;
  const parsed = typeof value === 'number' ? value : Number(value);
  return Number.isFinite(parsed) ? parsed : 0;
}

export function fmtMoney(
  value: string | number | null | undefined,
  currency: Currency | string = 'USD',
  opts: { signed?: boolean; decimals?: number } = {},
): string {
  if (value === null || value === undefined || value === '') return '—';
  const n = num(value);
  const decimals = opts.decimals ?? (currency === 'JPY' ? 0 : 2);
  const sign = opts.signed ? (n > 0 ? '+' : n < 0 ? '-' : '') : n < 0 ? '-' : '';
  const abs = Math.abs(n).toLocaleString('en-US', {
    minimumFractionDigits: decimals,
    maximumFractionDigits: decimals,
  });
  return `${sign}${currencySymbol(currency)}${abs}`;
}

export function fmtMoneyParts(
  value: string | number | null | undefined,
  currency: Currency | string = 'USD',
  signed = false,
): { whole: string; frac: string } {
  const full = fmtMoney(value, currency, { signed });
  const dot = full.lastIndexOf('.');
  if (dot === -1) return { whole: full, frac: '' };
  return { whole: full.slice(0, dot), frac: full.slice(dot) };
}

export function fmtPct(
  value: string | number | null | undefined,
  signed = true,
  decimals = 2,
): string {
  if (value === null || value === undefined || value === '') return '—';
  const n = num(value);
  const sign = signed && n > 0 ? '+' : '';
  return `${sign}${n.toFixed(decimals)}%`;
}

export function fmtQty(value: string | number | null | undefined): string {
  if (value === null || value === undefined || value === '') return '—';
  const n = num(value);
  if (Number.isInteger(n)) return n.toLocaleString('en-US');
  return n.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 6 });
}

export function fmtCompact(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '—';
  const abs = Math.abs(value);
  if (abs >= 1e12) return `${(value / 1e12).toFixed(2)}T`;
  if (abs >= 1e9) return `${(value / 1e9).toFixed(2)}B`;
  if (abs >= 1e6) return `${(value / 1e6).toFixed(2)}M`;
  if (abs >= 1e3) return `${(value / 1e3).toFixed(1)}K`;
  return value.toLocaleString('en-US');
}

/** Axis-friendly money: `$120k`, `$1.25M`, `€950`. */
export function fmtMoneyCompact(value: number, currency: Currency | string = 'USD'): string {
  const sym = currencySymbol(currency);
  const sign = value < 0 ? '-' : '';
  const abs = Math.abs(value);
  const trim = (n: number, d: number) =>
    d > 0 ? n.toFixed(d).replace(/\.?0+$/, '') : Math.round(n).toString();
  if (abs >= 1e9) return `${sign}${sym}${trim(abs / 1e9, 2)}B`;
  if (abs >= 1e6) return `${sign}${sym}${trim(abs / 1e6, 2)}M`;
  if (abs >= 1e3) return `${sign}${sym}${trim(abs / 1e3, abs >= 1e5 ? 0 : 1)}k`;
  return `${sign}${sym}${trim(abs, 0)}`;
}

export function signClass(value: string | number | null | undefined): 'up' | 'down' | 'muted' {
  if (value === null || value === undefined || value === '') return 'muted';
  const n = num(value);
  if (n > 0) return 'up';
  if (n < 0) return 'down';
  return 'muted';
}

export function todayIso(): string {
  return new Date().toISOString().slice(0, 10);
}
