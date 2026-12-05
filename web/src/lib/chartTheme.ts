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
  "'IBM Plex Mono', 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, monospace";

export function getChartPalette(theme: 'dark' | 'light'): ChartPalette {
  if (theme === 'light') {
    return {
      bg: '#f4f5f3',
      text: '#626e7e',
      grid: '#e6eae7',
      border: '#d7dcd8',
      up: '#127862',
      upTop: 'rgba(18, 120, 98, 0.2)',
      upBot: 'rgba(18, 120, 98, 0.01)',
      down: '#ba3636',
      downTop: 'rgba(186, 54, 54, 0.18)',
      downBot: 'rgba(186, 54, 54, 0.01)',
      line: '#141921',
      basis: '#1d4e9e',
      ema: '#1d4e9e',
      sma: '#6b46c1',
      accent: '#1d4e9e',
      zero: '#8a95a5',
      warn: '#a66910',
      volUp: 'rgba(18, 120, 98, 0.28)',
      volDown: 'rgba(186, 54, 54, 0.28)',
    };
  }

  return {
    bg: '#11151b',
    text: '#8490a3',
    grid: '#1b222d',
    border: '#262e3c',
    up: '#28b899',
    upTop: 'rgba(40, 184, 153, 0.24)',
    upBot: 'rgba(40, 184, 153, 0.01)',
    down: '#e35d5b',
    downTop: 'rgba(227, 93, 91, 0.22)',
    downBot: 'rgba(227, 93, 91, 0.01)',
    line: '#eaecf0',
    basis: '#689ef5',
    ema: '#689ef5',
    sma: '#a78bfa',
    accent: '#689ef5',
    zero: '#5d687b',
    warn: '#e2a43b',
    volUp: 'rgba(40, 184, 153, 0.28)',
    volDown: 'rgba(227, 93, 91, 0.28)',
  };
}
