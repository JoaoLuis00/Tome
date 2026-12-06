export interface FuzzyField {
  text: string;
  weight?: number;
}

export interface TextSegment {
  text: string;
  hit: boolean;
}

const WORD_BOUNDARY = /[\s\-_./·()]+/;

function scoreTokenAgainstText(token: string, rawText: string): number {
  const text = rawText.toLowerCase();
  if (!text || !token) return 0;

  if (text === token) return 120;
  if (text.startsWith(token)) return 96 - Math.min(12, text.length - token.length) * 0.25;

  // Word-boundary prefix match (e.g. "pdufa" in "VX-548 PDUFA Decision")
  const idx = text.indexOf(token);
  if (idx !== -1) {
    const prev = idx > 0 ? text[idx - 1] : ' ';
    const atBoundary = WORD_BOUNDARY.test(prev);
    return (atBoundary ? 82 : 66) - Math.min(16, idx * 0.35);
  }

  // Ordered subsequence match (e.g. "vtx" -> "vrtx", "bkr" -> "baker")
  if (token.length < 2) return 0;
  let ti = 0;
  let consecutive = 0;
  let maxConsecutive = 0;
  let boundaryHits = 0;
  let firstIdx = -1;
  let lastIdx = -1;

  for (let i = 0; i < text.length && ti < token.length; i += 1) {
    if (text[i] === token[ti]) {
      if (firstIdx === -1) firstIdx = i;
      if (lastIdx === i - 1) {
        consecutive += 1;
      } else {
        consecutive = 1;
      }
      if (consecutive > maxConsecutive) maxConsecutive = consecutive;
      if (i === 0 || WORD_BOUNDARY.test(text[i - 1])) {
        boundaryHits += 1;
      }
      lastIdx = i;
      ti += 1;
    }
  }

  if (ti !== token.length) return 0;

  const span = lastIdx - firstIdx + 1;
  const density = token.length / span;
  // Reject very sparse accidental subsequence hits on long strings
  if (density < 0.28 && boundaryHits < 2) return 0;

  const score =
    26 +
    density * 22 +
    Math.min(10, (maxConsecutive - 1) * 4) +
    Math.min(12, boundaryHits * 4) -
    Math.min(10, firstIdx * 0.25);

  return Math.max(12, score);
}

/**
 * Scores a multi-token fuzzy query against weighted fields.
 * Every token must match at least one field; returns 0 when there is no match.
 */
export function fuzzyScore(query: string, fields: FuzzyField[]): number {
  const trimmed = query.trim().toLowerCase();
  if (!trimmed) return 1;

  const tokens = trimmed.split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return 1;

  let total = 0;
  for (const token of tokens) {
    let best = 0;
    for (const f of fields) {
      if (!f.text) continue;
      const base = scoreTokenAgainstText(token, f.text);
      if (base > 0) {
        const weighted = base * (f.weight ?? 1);
        if (weighted > best) best = weighted;
      }
    }
    if (best === 0) return 0;
    total += best;
  }

  return total / tokens.length;
}

/**
 * Splits `text` into highlighted and non-highlighted segments for display.
 * Prefers contiguous substring matches per token, falling back to subsequence highlights.
 */
export function highlightFuzzy(text: string, query: string): TextSegment[] {
  const trimmed = query.trim().toLowerCase();
  if (!trimmed || !text) return [{ text, hit: false }];

  const lower = text.toLowerCase();
  const mask = new Array<boolean>(text.length).fill(false);
  const tokens = trimmed.split(/\s+/).filter(Boolean);

  for (const token of tokens) {
    const idx = lower.indexOf(token);
    if (idx !== -1) {
      for (let i = idx; i < idx + token.length; i += 1) {
        mask[i] = true;
      }
      continue;
    }
    if (token.length < 2) continue;
    const indices: number[] = [];
    let boundaryHits = 0;
    let ti = 0;
    for (let i = 0; i < lower.length && ti < token.length; i += 1) {
      if (lower[i] === token[ti]) {
        if (i === 0 || WORD_BOUNDARY.test(lower[i - 1])) {
          boundaryHits += 1;
        }
        indices.push(i);
        ti += 1;
      }
    }
    if (ti === token.length) {
      const span = indices[indices.length - 1] - indices[0] + 1;
      if (token.length / span >= 0.28 || boundaryHits >= 2) {
        for (const i of indices) mask[i] = true;
      }
    }
  }

  const out: TextSegment[] = [];
  let curHit = mask[0];
  let start = 0;
  for (let i = 1; i < text.length; i += 1) {
    if (mask[i] !== curHit) {
      out.push({ text: text.slice(start, i), hit: curHit });
      start = i;
      curHit = mask[i];
    }
  }
  out.push({ text: text.slice(start), hit: curHit });
  return out;
}
