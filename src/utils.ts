// Shared DOM escaping and API error parsing utilities for Web Studio.

import type { ApiErrorResponse } from './types.js';

export function escapeHtml(str: string): string {
  return str
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

export async function readApiError(res: Response): Promise<string> {
  const raw = await res.text();
  try {
    const parsed = JSON.parse(raw) as Partial<ApiErrorResponse>;
    if (parsed && typeof parsed.error === 'string' && parsed.error.length > 0) {
      return parsed.error;
    }
  } catch {
    // Fall back to plain response text when body is not JSON.
  }
  return raw || `HTTP ${res.status}`;
}
