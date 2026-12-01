import type { Candle } from './types';

export interface SeriesPoint {
  time: number;
  value: number;
}

export function computeEma(candles: Candle[], period: number): SeriesPoint[] {
  if (candles.length < period) return [];
  const k = 2 / (period + 1);
  let sum = 0;
  for (let i = 0; i < period; i++) {
    sum += Number(candles[i].close);
  }
  let prev = sum / period;
  const out: SeriesPoint[] = [{ time: candles[period - 1].timestamp, value: prev }];
  for (let i = period; i < candles.length; i++) {
    const close = Number(candles[i].close);
    prev = close * k + prev * (1 - k);
    out.push({ time: candles[i].timestamp, value: prev });
  }
  return out;
}

export function computeSma(candles: Candle[], period: number): SeriesPoint[] {
  if (candles.length < period) return [];
  const out: SeriesPoint[] = [];
  let sum = 0;
  for (let i = 0; i < candles.length; i++) {
    sum += Number(candles[i].close);
    if (i >= period) {
      sum -= Number(candles[i - period].close);
    }
    if (i >= period - 1) {
      out.push({ time: candles[i].timestamp, value: sum / period });
    }
  }
  return out;
}
