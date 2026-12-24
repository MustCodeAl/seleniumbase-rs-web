// Rendering helpers for the active browser sessions list in Browser Studio.

import type { SessionSummary } from './types.js';
import { escapeHtml } from './utils.js';

export interface SessionListCallbacks {
  onFocus: (sessionId: string) => void;
  onClose: (sessionId: string, button: HTMLButtonElement) => void;
}

export function renderSessionsList(
  sessions: SessionSummary[],
  activeSessionId: string | null,
  callbacks: SessionListCallbacks
): void {
  const container = document.getElementById('studio-sessions-list');
  if (!container) return;

  if (sessions.length === 0) {
    container.innerHTML = '<p class="section-desc" style="margin-bottom: 0;">No active browser sessions.</p>';
    return;
  }

  container.innerHTML = `
    <table class="data-table">
      <thead>
        <tr>
          <th>Session</th>
          <th>Engine</th>
          <th>Persona</th>
          <th>URL</th>
          <th>Events</th>
          <th>Actions</th>
        </tr>
      </thead>
      <tbody>
        ${sessions
          .map((s) => {
            const isFocused = s.id === activeSessionId;
            return `
            <tr>
              <td class="font-mono">${escapeHtml(s.id)} ${isFocused ? '<span class="badge badge-success">Active</span>' : ''}</td>
              <td>${escapeHtml(s.engine.toUpperCase())}</td>
              <td>${escapeHtml(s.persona)}</td>
              <td class="url-cell font-mono" title="${escapeHtml(s.current_url)}">${escapeHtml(s.current_url || 'about:blank')}</td>
              <td>${s.network_events_count}</td>
              <td>
                <div class="topbar-actions">
                  <button type="button" class="btn btn-secondary btn-sm" data-focus-session="${escapeHtml(s.id)}">Focus</button>
                  <button type="button" class="btn btn-outline btn-sm" data-close-session="${escapeHtml(s.id)}">Close</button>
                </div>
              </td>
            </tr>`;
          })
          .join('')}
      </tbody>
    </table>`;

  container.querySelectorAll<HTMLButtonElement>('[data-focus-session]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const id = btn.getAttribute('data-focus-session');
      if (id) callbacks.onFocus(id);
    });
  });

  container.querySelectorAll<HTMLButtonElement>('[data-close-session]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const id = btn.getAttribute('data-close-session');
      if (id) callbacks.onClose(id, btn);
    });
  });
}
