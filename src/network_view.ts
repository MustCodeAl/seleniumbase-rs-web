// Rendering and export helpers for the CDP Streaming & HAR Inspector tab.

import type { LogEventView, NetworkEventView } from './types.js';
import { escapeHtml } from './utils.js';

interface HarEntry {
  startedDateTime: string;
  time: number;
  request: {
    method: string;
    url: string;
    httpVersion: string;
    cookies: unknown[];
    headers: unknown[];
    queryString: unknown[];
    headersSize: number;
    bodySize: number;
  };
  response: {
    status: number;
    statusText: string;
    httpVersion: string;
    cookies: unknown[];
    headers: unknown[];
    content: {
      size: number;
      mimeType: string;
    };
    redirectURL: string;
    headersSize: number;
    bodySize: number;
  };
  cache: Record<string, never>;
  timings: {
    send: number;
    wait: number;
    receive: number;
  };
  _resourceType: string;
}

interface HarArchive {
  log: {
    version: '1.2';
    creator: {
      name: string;
      version: string;
    };
    pages: Array<{
      startedDateTime: string;
      id: string;
      title: string;
      pageTimings: {
        onContentLoad: number;
        onLoad: number;
      };
    }>;
    entries: HarEntry[];
  };
}

export function updateBiDiCounters(events: NetworkEventView[], totalBytes: number, logsCount = 0): void {
  const packetCount = document.getElementById('bidi-packet-count');
  const bytesTransferred = document.getElementById('bidi-bytes-transferred');
  const logCount = document.getElementById('bidi-log-count');

  if (packetCount) packetCount.textContent = String(events.length);
  if (bytesTransferred) bytesTransferred.textContent = `${(totalBytes / 1024).toFixed(1)} KB`;
  if (logCount) logCount.textContent = String(logsCount);
}

export function renderNetworkTable(events: NetworkEventView[], activeFilter: string): void {
  const tbody = document.getElementById('network-tbody');
  if (!tbody) return;

  const filtered = events.filter((e) => {
    if (activeFilter === 'all') return true;
    const resourceType = e.resource_type.toLowerCase();
    if (activeFilter === 'fetch') {
      return resourceType.includes('fetch') || resourceType.includes('xhr');
    }
    return resourceType.includes(activeFilter.toLowerCase());
  });

  if (filtered.length === 0) {
    tbody.innerHTML = '<tr><td colspan="5" class="text-center">No network events captured yet.</td></tr>';
    return;
  }

  tbody.innerHTML = filtered
    .slice()
    .reverse()
    .map(
      (e) => `
      <tr>
        <td><span class="badge-method">${escapeHtml(e.method)}</span></td>
        <td><span class="badge-status ${e.status >= 200 && e.status < 400 ? 'status-ok' : ''}">${e.status}</span></td>
        <td class="url-cell" title="${escapeHtml(e.url)}">${escapeHtml(e.url)}</td>
        <td>${escapeHtml(e.resource_type)}</td>
        <td class="font-mono">${e.time_ms}ms</td>
      </tr>`
    )
    .join('');
}

export function renderLogEvents(logs: LogEventView[]): void {
  const container = document.getElementById('network-log-stream');
  if (!container) return;

  if (logs.length === 0) {
    container.innerHTML = '<div class="log-entry">No browser console/log events captured yet.</div>';
    return;
  }

  container.innerHTML = logs
    .slice(-50)
    .reverse()
    .map((entry) => {
      const ts = entry.timestamp_ms > 0 ? new Date(entry.timestamp_ms).toLocaleTimeString() : '--:--:--';
      const urlSuffix = entry.url ? ` (${escapeHtml(entry.url)})` : '';
      return `<div class="log-entry">[${escapeHtml(ts)}] [${escapeHtml(entry.source)}:${escapeHtml(entry.level)}] ${escapeHtml(entry.text)}${urlSuffix}</div>`;
    })
    .join('');
}

function triggerBlobDownload(content: string, mimeType: string, filename: string): void {
  const blob = new Blob([content], { type: mimeType });
  const objectUrl = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = objectUrl;
  anchor.download = filename;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(objectUrl), 1000);
}

export function downloadNetworkJsonl(events: NetworkEventView[]): void {
  const jsonl = events.map((e) => JSON.stringify(e)).join('\n');
  triggerBlobDownload(jsonl, 'application/x-ndjson', `seleniumbase_cdp_network_${Date.now()}.jsonl`);
}

function buildHar12(events: NetworkEventView[], sessionId?: string | null): HarArchive {
  const startedIso = new Date().toISOString();
  const pageId = sessionId || 'page_1';
  const entries: HarEntry[] = events.map((ev) => ({
    startedDateTime: startedIso,
    time: ev.time_ms,
    request: {
      method: ev.method || 'GET',
      url: ev.url,
      httpVersion: 'HTTP/1.1',
      cookies: [],
      headers: [],
      queryString: [],
      headersSize: -1,
      bodySize: -1,
    },
    response: {
      status: ev.status,
      statusText: ev.status >= 200 && ev.status < 400 ? 'OK' : ev.status === 0 ? 'Failed' : 'Error',
      httpVersion: 'HTTP/1.1',
      cookies: [],
      headers: [],
      content: {
        size: ev.size,
        mimeType: 'application/octet-stream',
      },
      redirectURL: '',
      headersSize: -1,
      bodySize: ev.size,
    },
    cache: {},
    timings: {
      send: 0,
      wait: ev.time_ms,
      receive: 0,
    },
    _resourceType: ev.resource_type,
  }));

  return {
    log: {
      version: '1.2',
      creator: {
        name: 'SeleniumBase-RS Web Studio',
        version: '0.19.0',
      },
      pages: [
        {
          startedDateTime: startedIso,
          id: pageId,
          title: sessionId ? `Session ${sessionId}` : 'Active Browser Session',
          pageTimings: {
            onContentLoad: -1,
            onLoad: -1,
          },
        },
      ],
      entries,
    },
  };
}

export function downloadNetworkHar(events: NetworkEventView[], sessionId?: string | null): void {
  const har = buildHar12(events, sessionId);
  const json = `${JSON.stringify(har, null, 2)}\n`;
  triggerBlobDownload(json, 'application/json', `seleniumbase_cdp_network_${Date.now()}.har`);
}
