export interface ChartPalette {
  bg: string;
  text: string;
  grid: string;
  border: string;
  up: string;
  upTop: string;
  upBot: string;
  down: string;
  downTop: string;
  downBot: string;
  line: string;
  basis: string;
  ema: string;
  sma: string;
  accent: string;
  zero: string;
  warn: string;
  volUp: string;
  volDown: string;
}

export const CHART_FONT_FAMILY =
  "'Source Code Pro', ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace";

export function getChartPalette(theme: 'dark' | 'light'): ChartPalette {
  if (theme === 'light') {
    return {
      bg: '#ffffff',
      text: '#545b66',
      grid: '#dfe2dc',
      border: '#c9cdc4',
      up: '#127862',
      upTop: 'rgba(18, 120, 98, 0.18)',
      upBot: 'rgba(18, 120, 98, 0.0)',
      down: '#ba3636',
      downTop: 'rgba(186, 54, 54, 0.16)',
      downBot: 'rgba(186, 54, 54, 0.0)',
      line: '#141921',
      basis: '#1d4e9e',
      ema: '#1d4e9e',
      sma: '#6b4cc2',
      accent: '#1d4e9e',
      zero: '#78808c',
      warn: '#b56928',
      volUp: 'rgba(18, 120, 98, 0.28)',
      volDown: 'rgba(186, 54, 54, 0.28)',
    };
  }

  return {
    bg: '#171c24',
    text: '#8d9199',
    grid: '#1f252f',
    border: '#2c323d',
    up: '#28b899',
    upTop: 'rgba(40, 184, 153, 0.22)',
    upBot: 'rgba(40, 184, 153, 0.0)',
    down: '#e35d5b',
    downTop: 'rgba(227, 93, 91, 0.2)',
    downBot: 'rgba(227, 93, 91, 0.0)',
    line: '#eef0f9',
    basis: '#689ef5',
    ema: '#689ef5',
    sma: '#9b7ff5',
    accent: '#689ef5',
    zero: '#656a74',
    warn: '#e09f5a',
    volUp: 'rgba(40, 184, 153, 0.28)',
    volDown: 'rgba(227, 93, 91, 0.28)',
  };
}
