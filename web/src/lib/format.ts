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

export function safeHttpUrl(raw?: string | null): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  try {
    const parsed = new URL(trimmed);
    return parsed.protocol === 'http:' || parsed.protocol === 'https:' ? parsed.toString() : null;
  } catch {
    return null;
  }
}

export function parseOptionalNum(val: string | number | null | undefined): number | null {
  if (val === null || val === undefined || val === '') return null;
  const n = typeof val === 'number' ? val : Number(val);
  return Number.isFinite(n) ? n : null;
}

export function fmtCompactMoney(val: string | number | null | undefined, ccy = 'USD'): string {
  const n = parseOptionalNum(val);
  if (n === null) return '—';
  const sign = n < 0 ? '-' : '';
  return `${sign}${currencySymbol(ccy)}${fmtCompact(Math.abs(n))}`;
}

export function fmtUsdCompact(raw: string | number | null | undefined): string {
  if (raw === null || raw === undefined || raw === '') return '—';
  const n = Number(raw);
  if (!Number.isFinite(n)) return typeof raw === 'string' ? raw : '—';
  const sign = n < 0 ? '-' : '';
  const abs = Math.abs(n);
  if (abs >= 1e9) return `${sign}$${(abs / 1e9).toFixed(2)}B`;
  if (abs >= 1e6) return `${sign}$${(abs / 1e6).toFixed(1)}M`;
  if (abs >= 1e3) return `${sign}$${(abs / 1e3).toFixed(0)}K`;
  return `${sign}$${abs.toFixed(0)}`;
}

export function fmtDec(val: string | null | undefined, digits = 2): string {
  if (val == null || val === '') return '—';
  const n = Number(val);
  return Number.isFinite(n) ? n.toFixed(digits) : val;
}

export function countdownLabel(outcome: string, daysUntil: number): string {
  if (outcome !== 'upcoming') return outcome.toUpperCase();
  if (daysUntil === 0) return 'Today';
  if (daysUntil > 0) return `in ${daysUntil}d`;
  return `${Math.abs(daysUntil)}d overdue`;
}

export function optStr(raw: string): string | null {
  const trimmed = raw.trim();
  return trimmed ? trimmed : null;
}

export function legLabel(pc: string): string {
  if (pc === 'call') return 'CALL';
  if (pc === 'put') return 'PUT';
  return 'SH';
}

export function actionBadge(action: string, deltaPct?: string | null): string {
  if (action === 'new') return 'NEW';
  if (action === 'exited') return 'EXITED';
  if (action === 'unchanged') return 'FLAT';
  if (deltaPct !== null && deltaPct !== undefined) return fmtPct(deltaPct, true, 1);
  return action === 'added' ? 'ADDED' : 'TRIMMED';
}

export function stanceClass(stance?: string | null): string {
  if (stance === 'bullish' || stance === 'bearish' || stance === 'neutral') return stance;
  return '';
}

export function calcUpside(target?: string | null, price?: string | null): number | null {
  if (!target || !price) return null;
  const t = num(target);
  const p = num(price);
  if (t <= 0 || p <= 0) return null;
  return ((t - p) / p) * 100;
}
