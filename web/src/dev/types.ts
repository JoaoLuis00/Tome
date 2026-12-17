export type DevIssueSeverity = 'bug' | 'polish' | 'question';
export type DevIssueStatus = 'open' | 'resolved';

export interface DevIssueRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface DevIssueTarget {
  svelteFile: string | null;
  svelteLine: number | null;
  svelteColumn: number | null;
  componentStack: string[];
  selector: string;
  tag: string;
  id: string | null;
  classes: string[];
  textSnippet: string;
  rect: DevIssueRect;
}

export interface DevIssueErrorEntry {
  kind: 'console' | 'window' | 'rejection' | 'fetch';
  message: string;
  timestamp: string;
  url?: string;
  status?: number;
}

export interface DevIssueContext {
  url: string;
  pathname: string;
  theme: string;
  viewport: { width: number; height: number };
  activeTab: string | null;
  activePortfolio: string | null;
  recentErrors: DevIssueErrorEntry[];
}

export interface DevIssue {
  id: string;
  status: DevIssueStatus;
  severity: DevIssueSeverity;
  prompt: string;
  target: DevIssueTarget | null;
  context: DevIssueContext | null;
  attachmentPath: string | null;
  createdAt: string;
  updatedAt: string;
  resolutionNote: string | null;
}

export interface DevIssuesFile {
  version: number;
  issues: DevIssue[];
}

export interface CreateDevIssueInput {
  prompt: string;
  severity?: DevIssueSeverity;
  target?: DevIssueTarget | null;
  context?: DevIssueContext | null;
  attachmentDataUrl?: string | null;
}

export function formatTargetLabel(target: DevIssueTarget | null | undefined): string {
  if (!target) return 'No element selected';
  if (target.svelteFile) {
    return target.svelteLine ? `${target.svelteFile}:${target.svelteLine}` : target.svelteFile;
  }
  return target.selector || target.tag;
}

export function formatIssuePrompt(issue: Pick<DevIssue, 'id' | 'severity' | 'prompt' | 'target' | 'context' | 'attachmentPath'>): string {
  const lines: string[] = [];
  const headerId = issue.id ? `${issue.id} ` : '';
  lines.push(`### [${issue.severity.toUpperCase()}] ${headerId}`.trim());
  lines.push(issue.prompt.trim());

  if (issue.target) {
    const t = issue.target;
    const loc = t.svelteFile
      ? `${t.svelteFile}${t.svelteLine ? `:${t.svelteLine}` : ''}${t.svelteColumn ? `:${t.svelteColumn}` : ''}`
      : 'unknown';
    lines.push('');
    lines.push(`- **Source**: \`${loc}\``);
    if (t.componentStack.length > 0) {
      lines.push(`- **Component stack**: ${t.componentStack.map((c) => `\`${c}\``).join(' -> ')}`);
    }
    lines.push(`- **Selector**: \`${t.selector}\` (${t.rect.width}x${t.rect.height}px)`);
    if (t.textSnippet) {
      lines.push(`- **Text**: "${t.textSnippet}"`);
    }
  }

  if (issue.context) {
    const c = issue.context;
    const metaParts = [
      c.activeTab ? `tab=${c.activeTab}` : null,
      c.activePortfolio ? `portfolio=${c.activePortfolio}` : null,
      `theme=${c.theme}`,
      `viewport=${c.viewport.width}x${c.viewport.height}`,
    ].filter(Boolean);
    lines.push(`- **App state**: ${metaParts.join(' · ')}`);
    if (c.recentErrors.length > 0) {
      lines.push(`- **Recent errors (${c.recentErrors.length})**:`);
      for (const err of c.recentErrors.slice(-3)) {
        lines.push(`  - [${err.kind}] ${err.message}`);
      }
    }
  }

  if (issue.attachmentPath) {
    lines.push(`- **Screenshot**: \`${issue.attachmentPath}\``);
  }

  return lines.join('\n');
}

export function formatOpenIssuesPrompt(issues: DevIssue[]): string {
  const open = issues.filter((item) => item.status === 'open');
  if (open.length === 0) return 'No open dev issues in .tome-dev/issues.json.';
  const intro = `Fix the following ${open.length} open Tome UI issue${open.length === 1 ? '' : 's'} (stored in \`.tome-dev/issues.json\`):`;
  return [intro, ...open.map((issue) => formatIssuePrompt(issue))].join('\n\n');
}
