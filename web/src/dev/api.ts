import type {
  CreateDevIssueInput,
  DevIssue,
  DevIssueSeverity,
  DevIssueStatus,
  DevIssuesFile,
} from './types';

const BASE = '/__tome-dev';

async function requestJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, {
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...(init?.headers ?? {}),
    },
  });

  if (!res.ok) {
    let message = `HTTP ${res.status}`;
    try {
      const body = (await res.json()) as { error?: string };
      if (body?.error) message = body.error;
    } catch {
      // ignore non-JSON error body
    }
    throw new Error(message);
  }

  return (await res.json()) as T;
}

export function listIssues(): Promise<DevIssuesFile> {
  return requestJson<DevIssuesFile>(`${BASE}/issues`);
}

export function createIssue(payload: CreateDevIssueInput): Promise<DevIssue> {
  return requestJson<DevIssue>(`${BASE}/issues`, {
    method: 'POST',
    body: JSON.stringify(payload),
  });
}

export function updateIssue(
  id: string,
  patch: {
    status?: DevIssueStatus;
    severity?: DevIssueSeverity;
    prompt?: string;
    resolutionNote?: string | null;
  },
): Promise<DevIssue> {
  return requestJson<DevIssue>(`${BASE}/issues/${encodeURIComponent(id)}`, {
    method: 'PATCH',
    body: JSON.stringify(patch),
  });
}

export function deleteIssue(id: string): Promise<{ deleted: boolean }> {
  return requestJson<{ deleted: boolean }>(`${BASE}/issues/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}

export function clearResolvedIssues(): Promise<{ removed: number }> {
  return requestJson<{ removed: number }>(`${BASE}/issues/resolved`, {
    method: 'DELETE',
  });
}
