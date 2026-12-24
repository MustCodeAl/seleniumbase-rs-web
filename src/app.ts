// Web Studio controller; API types are generated from src/main.rs via tsync.

import {
  createDefaultPersonas,
  renderPairwiseTable,
  renderWebStepperDeck,
  type WebPersonaState,
} from './multilogin_view.js';
import {
  downloadNetworkHar,
  downloadNetworkJsonl,
  renderLogEvents,
  renderNetworkTable,
  updateBiDiCounters,
} from './network_view.js';
import { renderSessionsList } from './sessions_view.js';
import { initConverterPanel, initCrawlerPanel, initExtractorPanel } from './studio_panels.js';
import type {
  ActionRunRequest,
  ActionRunResponse,
  DeleteSessionResponse,
  LogEventView,
  MultiLoginRunRequest,
  MultiLoginRunResponse,
  NetworkEventView,
  NetworkEventsResponse,
  ScreenshotRequest,
  ScreenshotResponse,
  SessionListResponse,
  SessionSummary,
  SolveCaptchaRequest,
  SolveCaptchaResponse,
} from './types.js';
import { escapeHtml, readApiError } from './utils.js';

interface StudioState {
  currentTab: string;
  activeSessionId: string | null;
  sessions: SessionSummary[];
  isSessionActive: boolean;
  isCrawling: boolean;
  isStreaming: boolean;
  networkEvents: NetworkEventView[];
  logEvents: LogEventView[];
  activeFilter: string;
  totalBytes: number;
}

class SeleniumBaseWebStudio {
  private state: StudioState = {
    currentTab: 'studio',
    activeSessionId: null,
    sessions: [],
    isSessionActive: false,
    isCrawling: false,
    isStreaming: true,
    networkEvents: [],
    logEvents: [],
    activeFilter: 'all',
    totalBytes: 0,
  };

  private personas: WebPersonaState[] = createDefaultPersonas();
  private networkPollTimer: number | null = null;
  private networkPollController: AbortController | null = null;

  constructor() {
    this.initNavigation();
    this.initStudio();
    initExtractorPanel();
    initConverterPanel();
    initCrawlerPanel();
    this.initNetwork();
    this.initMultiLogin();
    window.addEventListener('pagehide', () => this.stopNetworkPolling());
    this.syncExistingSession().catch((err) => {
      this.logStudio(`[SESSION] Sync skipped: ${(err as Error).message}`);
    });
  }

  private async syncExistingSession(): Promise<void> {
    await this.refreshSessions();
    await this.refreshNetwork(true);
  }

  private async refreshSessions(): Promise<void> {
    const res = await fetch('/api/sessions');
    if (!res.ok) return;
    const data: SessionListResponse = await res.json();
    this.state.sessions = data.sessions;
    this.state.activeSessionId = data.active_session_id ?? null;
    this.state.isSessionActive = Boolean(data.active_session_id);
    renderSessionsList(this.state.sessions, this.state.activeSessionId, {
      onFocus: (id) => {
        this.state.activeSessionId = id;
        this.state.isSessionActive = true;
        this.refreshSessions().catch((err) => {
          this.logStudio(`[SESSION] Refresh failed: ${(err as Error).message}`);
        });
        this.refreshNetwork(true).catch((err) => {
          this.logStudio(`[NETWORK] Refresh failed: ${(err as Error).message}`);
        });
      },
      onClose: (id, btn) => {
        btn.disabled = true;
        this.closeSession(id).catch((err) => {
          this.logStudio(`[SESSION ERROR] ${(err as Error).message}`);
          btn.disabled = false;
        });
      },
    });
    this.updateStreamStatusIndicator();
  }

  private async closeSession(sessionId: string): Promise<void> {
    const res = await fetch(`/api/sessions/${encodeURIComponent(sessionId)}`, {
      method: 'DELETE',
    });
    if (!res.ok) throw new Error(await readApiError(res));
    const data: DeleteSessionResponse = await res.json();
    this.logStudio(`[SESSION] Closed ${data.id}`);
    await this.refreshSessions();
    if (!this.state.activeSessionId) {
      const viewportStatus = document.getElementById('viewport-status');
      if (viewportStatus) {
        viewportStatus.textContent = 'Ready';
        viewportStatus.className = 'badge';
      }
    }
    await this.refreshNetwork(true);
  }

  private initNavigation(): void {
    const navItems = document.querySelectorAll<HTMLButtonElement>('.nav-item');
    const tabHeading = document.getElementById('tab-heading');
    const tabSubtitle = document.getElementById('tab-subtitle');

    const headings: Record<string, { title: string; subtitle: string }> = {
      studio: {
        title: 'Browser Studio',
        subtitle: 'Visual browser automation and interactive step execution.',
      },
      extractor: {
        title: 'AI Web Extractor',
        subtitle: 'Extract token-efficient, LLM-ready Markdown and structured tables.',
      },
      converter: {
        title: 'Code Converter',
        subtitle: 'Convert Python Selenium/SeleniumBase/Playwright scripts to idiomatic Rust tests.',
      },
      crawler: {
        title: 'Web Crawler & Sitemap Explorer',
        subtitle: 'Explore sitemaps and crawl site hierarchies with real sb_cdp extraction.',
      },
      network: {
        title: 'WebDriver BiDi & Streaming HAR Inspector',
        subtitle: 'Live CDP network events captured during active browser sessions.',
      },
      multilogin: {
        title: 'Multi-Account Sessions Orchestrator',
        subtitle: 'Concurrent authenticated sessions with isolated BrowserContext cookie verification.',
      },
    };

    navItems.forEach((btn) => {
      btn.addEventListener('click', () => {
        const target = btn.getAttribute('data-tab');
        if (!target) return;

        navItems.forEach((b) => b.classList.remove('active'));
        btn.classList.add('active');

        document.querySelectorAll('.tab-pane').forEach((p) => p.classList.remove('active'));
        const pane = document.getElementById(`pane-${target}`);
        if (pane) pane.classList.add('active');

        this.state.currentTab = target;
        if (headings[target] && tabHeading && tabSubtitle) {
          tabHeading.textContent = headings[target].title;
          tabSubtitle.textContent = headings[target].subtitle;
        }
        if (target === 'network') {
          this.refreshNetwork(true).catch((err) => {
            this.logStudio(`[NETWORK] Refresh failed: ${(err as Error).message}`);
          });
          if (this.state.isStreaming) {
            this.startNetworkPolling();
          }
        } else {
          this.stopNetworkPolling();
        }
      });
    });

    const themeToggle = document.getElementById('btn-theme-toggle');
    themeToggle?.addEventListener('click', () => {
      document.body.classList.toggle('light-theme');
    });
  }

  private initStudio(): void {
    const urlInput = document.getElementById('studio-url') as HTMLInputElement | null;
    const engineSelect = document.getElementById('studio-engine') as HTMLSelectElement | null;
    const personaSelect = document.getElementById('studio-persona') as HTMLSelectElement | null;
    const proxyInput = document.getElementById('studio-proxy') as HTMLInputElement | null;
    const headlessCheck = document.getElementById('studio-headless') as HTMLInputElement | null;
    const btnRun = document.getElementById('btn-studio-run') as HTMLButtonElement | null;
    const btnScreenshot = document.getElementById('btn-studio-screenshot') as HTMLButtonElement | null;
    const btnSolve = document.getElementById('btn-studio-solve') as HTMLButtonElement | null;
    const viewportStatus = document.getElementById('viewport-status');
    const viewportPreview = document.getElementById('viewport-preview');
    const engineLabel = document.getElementById('current-engine-label');

    const stepAction = document.getElementById('step-action') as HTMLSelectElement | null;
    const stepSelector = document.getElementById('step-selector') as HTMLInputElement | null;
    const stepValue = document.getElementById('step-value') as HTMLInputElement | null;
    const btnRunStep = document.getElementById('btn-run-step') as HTMLButtonElement | null;
    const btnRefreshSessions = document.getElementById('btn-refresh-sessions') as HTMLButtonElement | null;

    const syncEngineLabel = () => {
      if (engineLabel && engineSelect && engineSelect.selectedIndex >= 0) {
        const text = engineSelect.options[engineSelect.selectedIndex].text;
        engineLabel.textContent = text.split(' ').slice(0, 2).join(' ');
      }
    };
    syncEngineLabel();
    engineSelect?.addEventListener('change', syncEngineLabel);

    btnRefreshSessions?.addEventListener('click', () => {
      this.refreshSessions().catch((err) => {
        this.logStudio(`[SESSION] Refresh failed: ${(err as Error).message}`);
      });
    });

    btnRun?.addEventListener('click', async () => {
      const url = urlInput?.value.trim() || 'https://nowsecure.nl';
      const engine = engineSelect?.value || 'uc';
      const persona = personaSelect?.value || 'windows';
      const proxy = proxyInput?.value.trim() || undefined;
      const headless = headlessCheck?.checked ?? true;

      if (!btnRun) return;
      btnRun.disabled = true;
      btnRun.textContent = 'Launching...';

      if (viewportStatus) {
        viewportStatus.textContent = 'Connecting...';
        viewportStatus.className = 'badge';
      }

      this.logStudio(`[SESSION] Launching ${engine.toUpperCase()} via sb_cdp (Persona: ${persona}, Headless: ${headless})...`);
      this.logStudio(`[NAVIGATION] Navigating to: ${url}`);

      const req: ActionRunRequest = { url, engine, persona, headless, proxy };

      try {
        const res = await fetch('/api/actions/run', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(req),
        });

        if (!res.ok) throw new Error(await readApiError(res));
        const data: ActionRunResponse = await res.json();

        this.state.activeSessionId = data.session_id;
        this.state.isSessionActive = true;
        this.logStudio(
          `[SESSION] ${data.session_id} ready (${data.status} OK, ${data.elapsed_ms}ms) — "${data.title || data.url}"`
        );
        if (viewportStatus) {
          viewportStatus.textContent = `Active (${data.status} OK)`;
          viewportStatus.className = 'badge badge-success';
        }

        if (viewportPreview) {
          viewportPreview.innerHTML = `
            <div style="width: 100%; height: 100%; display: flex; flex-direction: column; background: #090d13;">
              <div style="display: flex; align-items: center; gap: 8px; padding: 6px 12px; background: #161b22; border-bottom: 1px solid #30363d; font-size: 0.75rem; font-family: ui-monospace, monospace;">
                <span style="color: #3fb950; font-weight: 600;">${escapeHtml(data.session_id)}</span>
                <span style="color: #8b949e;">${escapeHtml(data.url)}</span>
                <span style="margin-left: auto; color: #8b949e;">${data.elapsed_ms}ms</span>
              </div>
              <div style="flex-grow: 1; padding: 18px; color: #f0f6fc; overflow: auto;">
                <h4 style="margin-bottom: 8px; color: #58a6ff;">${escapeHtml(data.title || 'Live Browser Session')}</h4>
                <p style="font-size: 0.82rem; color: #8b949e;">${escapeHtml(data.message)}</p>
                <p style="font-size: 0.78rem; color: #8b949e; margin-top: 8px;">Capture a screenshot to render the live viewport PNG frame.</p>
              </div>
            </div>`;
        }

        this.replaceSessionNetworkEvents(data.network_events, []);
        await this.refreshSessions();
      } catch (err) {
        this.logStudio(`[ERROR] ${(err as Error).message}`);
        if (viewportStatus) {
          viewportStatus.textContent = 'Error';
          viewportStatus.className = 'badge badge-danger';
        }
      } finally {
        btnRun.disabled = false;
        btnRun.textContent = 'Launch Session';
      }
    });

    btnRunStep?.addEventListener('click', async () => {
      const action = stepAction?.value || 'click';
      const selector = stepSelector?.value.trim() || '';
      const val = stepValue?.value.trim() || '';

      if (!selector && action !== 'scroll_down' && action !== 'scroll_up' && action !== 'solve') {
        this.logStudio('[STEP] Error: Please enter a target selector.');
        return;
      }

      if (!this.state.activeSessionId) {
        this.logStudio('[STEP] Error: Launch a browser session first.');
        return;
      }

      btnRunStep.disabled = true;
      btnRunStep.textContent = 'Executing...';
      this.logStudio(`[STEP] Action: ${action} | Selector: "${selector}" ${val ? '| Value: "' + val + '"' : ''}`);

      const req: ActionRunRequest = {
        session_id: this.state.activeSessionId,
        action,
        selector: selector || undefined,
        value: val || undefined,
      };

      try {
        const res = await fetch('/api/actions/run', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(req),
        });
        if (!res.ok) throw new Error(await readApiError(res));
        const data: ActionRunResponse = await res.json();

        this.logStudio(`[STEP] OK (${data.elapsed_ms}ms): ${data.message}`);
        if (data.output) {
          this.logStudio(`[OUTPUT] ${data.output}`);
        }
        this.replaceSessionNetworkEvents(data.network_events, this.state.logEvents);
        await this.refreshSessions();
      } catch (err) {
        this.logStudio(`[STEP ERROR] ${(err as Error).message}`);
      } finally {
        btnRunStep.disabled = false;
        btnRunStep.textContent = 'Run Step';
      }
    });

    btnScreenshot?.addEventListener('click', async () => {
      this.logStudio('[SCREENSHOT] Capturing live viewport PNG...');
      if (btnScreenshot) btnScreenshot.disabled = true;
      try {
        const req: ScreenshotRequest = {
          session_id: this.state.activeSessionId ?? undefined,
          url: this.state.activeSessionId ? undefined : urlInput?.value.trim() || undefined,
        };
        const res = await fetch('/api/actions/screenshot', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(req),
        });
        if (!res.ok) throw new Error(await readApiError(res));
        const data: ScreenshotResponse = await res.json();
        this.logStudio(`[SCREENSHOT] Saved ${data.bytes} bytes to ${data.path}`);

        if (viewportPreview && data.data_url) {
          viewportPreview.innerHTML = `
            <div style="width: 100%; height: 100%; display: flex; flex-direction: column; background: #090d13;">
              <div style="display: flex; align-items: center; gap: 8px; padding: 6px 12px; background: #161b22; border-bottom: 1px solid #30363d; font-size: 0.75rem; font-family: ui-monospace, monospace;">
                <span style="color: #3fb950; font-weight: 600;">PNG</span>
                <span style="color: #8b949e;">${escapeHtml(data.path)}</span>
                <span style="margin-left: auto; color: #8b949e;">${data.bytes} bytes</span>
              </div>
              <div style="flex-grow: 1; overflow: auto; display: flex; align-items: center; justify-content: center; padding: 8px;">
                <img src="${escapeHtml(data.data_url)}" alt="Live viewport capture" style="max-width: 100%; max-height: 100%; border-radius: 4px;" />
              </div>
            </div>`;
        }
      } catch (err) {
        this.logStudio(`[SCREENSHOT] ${(err as Error).message}`);
      } finally {
        if (btnScreenshot) btnScreenshot.disabled = false;
      }
    });

    btnSolve?.addEventListener('click', async () => {
      this.logStudio('[STEALTH] Running Page::solve_captcha_with on active session...');
      if (btnSolve) btnSolve.disabled = true;
      try {
        const req: SolveCaptchaRequest = {
          session_id: this.state.activeSessionId ?? undefined,
          url: this.state.activeSessionId ? undefined : urlInput?.value.trim() || undefined,
        };
        const res = await fetch('/api/actions/solve-captcha', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(req),
        });
        if (!res.ok) throw new Error(await readApiError(res));
        const data: SolveCaptchaResponse = await res.json();
        const details = data.evidence ? ` | Evidence: ${data.evidence}` : '';
        this.logStudio(`[STEALTH] ${data.message}${details}`);
      } catch (err) {
        this.logStudio(`[STEALTH] ${(err as Error).message}`);
      } finally {
        if (btnSolve) btnSolve.disabled = false;
      }
    });
  }

  private logStudio(msg: string): void {
    const logs = document.getElementById('studio-logs');
    if (!logs) return;
    const time = new Date().toLocaleTimeString();
    const entry = document.createElement('div');
    entry.className = 'log-entry';
    entry.textContent = `[${time}] ${msg}`;
    logs.appendChild(entry);
    logs.scrollTop = logs.scrollHeight;
  }

  private initNetwork(): void {
    const btnToggle = document.getElementById('btn-toggle-stream');
    const btnRefresh = document.getElementById('btn-refresh-network');
    const btnClear = document.getElementById('btn-clear-network');
    const btnExportJsonl = document.getElementById('btn-export-jsonl');
    const btnExportHar = document.getElementById('btn-export-har');
    const filterBtns = document.querySelectorAll<HTMLButtonElement>('.filter-btn');

    this.updateStreamStatusIndicator();

    btnToggle?.addEventListener('click', () => {
      this.state.isStreaming = !this.state.isStreaming;
      if (btnToggle) {
        btnToggle.textContent = this.state.isStreaming ? 'Stream: Active' : 'Stream: Paused';
        btnToggle.className = this.state.isStreaming ? 'btn btn-secondary btn-sm' : 'btn btn-outline btn-sm';
      }
      this.updateStreamStatusIndicator();
      if (this.state.isStreaming) {
        this.refreshNetwork(true).catch((err) => {
          this.logStudio(`[NETWORK] Refresh failed: ${(err as Error).message}`);
        });
        if (this.state.currentTab === 'network') {
          this.startNetworkPolling();
        }
      } else {
        this.stopNetworkPolling();
      }
    });

    btnRefresh?.addEventListener('click', () => {
      this.refreshNetwork(true).catch((err) => {
        this.logStudio(`[NETWORK] Refresh failed: ${(err as Error).message}`);
      });
    });

    btnClear?.addEventListener('click', () => {
      this.state.networkEvents = [];
      this.state.logEvents = [];
      this.state.totalBytes = 0;
      updateBiDiCounters(this.state.networkEvents, this.state.totalBytes, 0);
      renderNetworkTable(this.state.networkEvents, this.state.activeFilter);
      renderLogEvents(this.state.logEvents);
    });

    btnExportJsonl?.addEventListener('click', () => {
      downloadNetworkJsonl(this.state.networkEvents);
    });

    btnExportHar?.addEventListener('click', () => {
      downloadNetworkHar(this.state.networkEvents, this.state.activeSessionId);
    });

    filterBtns.forEach((btn) => {
      btn.addEventListener('click', () => {
        filterBtns.forEach((b) => b.classList.remove('active'));
        btn.classList.add('active');
        this.state.activeFilter = btn.getAttribute('data-filter') || 'all';
        renderNetworkTable(this.state.networkEvents, this.state.activeFilter);
      });
    });
  }

  private updateStreamStatusIndicator(): void {
    const badge = document.getElementById('network-stream-status');
    if (!badge) return;
    if (!this.state.isStreaming) {
      badge.textContent = 'Paused';
      badge.className = 'badge badge-warning';
    } else if (this.state.activeSessionId) {
      badge.textContent = `Live Polling (${this.state.activeSessionId})`;
      badge.className = 'badge badge-success';
    } else {
      badge.textContent = 'Live Polling (Global)';
      badge.className = 'badge';
    }
  }

  private startNetworkPolling(): void {
    if (this.networkPollTimer !== null) return;
    this.networkPollTimer = window.setInterval(() => {
      if (!this.state.isStreaming || this.state.currentTab !== 'network') {
        this.stopNetworkPolling();
        return;
      }
      this.refreshNetwork(false).catch((err) => {
        if ((err as Error).name !== 'AbortError') {
          this.logStudio(`[NETWORK] Poll failed: ${(err as Error).message}`);
        }
      });
    }, 1500);
  }

  private stopNetworkPolling(): void {
    if (this.networkPollTimer !== null) {
      window.clearInterval(this.networkPollTimer);
      this.networkPollTimer = null;
    }
    if (this.networkPollController) {
      this.networkPollController.abort();
      this.networkPollController = null;
    }
  }

  private async refreshNetwork(force: boolean): Promise<void> {
    if (!force && !this.state.isStreaming) return;
    this.networkPollController?.abort();
    const controller = new AbortController();
    this.networkPollController = controller;

    const endpoint = this.state.activeSessionId
      ? `/api/sessions/${encodeURIComponent(this.state.activeSessionId)}/network`
      : '/api/network/events';

    try {
      const res = await fetch(endpoint, { signal: controller.signal });
      if (!res.ok) return;
      const data: NetworkEventsResponse = await res.json();
      if (this.networkPollController !== controller) return;
      this.replaceSessionNetworkEvents(data.events, data.logs ?? [], force);
    } finally {
      if (this.networkPollController === controller) {
        this.networkPollController = null;
      }
    }
  }

  private replaceSessionNetworkEvents(
    events: NetworkEventView[],
    logs: LogEventView[] = [],
    force = false
  ): void {
    if (!force && !this.state.isStreaming) return;
    this.state.networkEvents = events;
    this.state.logEvents = logs;
    this.state.totalBytes = events.reduce((acc, ev) => acc + ev.size, 0);
    updateBiDiCounters(this.state.networkEvents, this.state.totalBytes, this.state.logEvents.length);
    renderNetworkTable(this.state.networkEvents, this.state.activeFilter);
    renderLogEvents(this.state.logEvents);
  }

  private initMultiLogin(): void {
    renderWebStepperDeck(this.personas);

    const btnLaunch = document.getElementById('btn-web-multilogin-run') as HTMLButtonElement | null;
    const btnReverify = document.getElementById('btn-web-reverify');
    const urlInput = document.getElementById('web-ml-url') as HTMLInputElement | null;
    const engineSelect = document.getElementById('web-ml-engine') as HTMLSelectElement | null;
    const userSelInput = document.getElementById('web-ml-user-sel') as HTMLInputElement | null;
    const passSelInput = document.getElementById('web-ml-pass-sel') as HTMLInputElement | null;
    const submitSelInput = document.getElementById('web-ml-submit-sel') as HTMLInputElement | null;
    const statusBadge = document.getElementById('web-ml-status-badge');
    const isolationBox = document.getElementById('web-isolation-box');

    btnLaunch?.addEventListener('click', async () => {
      const url = urlInput?.value.trim() || 'https://seleniumbase.io/simple/login';
      const engine = engineSelect?.value || 'cdp';
      const usernameSelector = userSelInput?.value.trim() || undefined;
      const passwordSelector = passSelInput?.value.trim() || undefined;
      const submitSelector = submitSelInput?.value.trim() || undefined;
      if (!btnLaunch) return;

      btnLaunch.disabled = true;
      btnLaunch.textContent = 'Running BrowserContexts...';
      if (statusBadge) {
        statusBadge.textContent = 'Running';
        statusBadge.className = 'badge badge-warning';
      }

      const accounts = this.personas.map((p, idx) => {
        const rowNum = idx + 1;
        const userEl = document.getElementById(`web-ml-user-${rowNum}`) as HTMLInputElement | null;
        const passEl = document.getElementById(`web-ml-pass-${rowNum}`) as HTMLInputElement | null;
        const username = userEl?.value.trim() || p.username;
        const password = passEl?.value || undefined;
        p.username = username;
        p.engine = engine === 'uc' ? 'UC Stealth' : 'Pure CDP';
        p.status = 'running';
        p.currentStep = 3;
        p.contextId = null;
        p.authenticated = false;
        p.cookies = [];
        p.elapsedMs = 0;
        p.message = '';
        return {
          username,
          role: p.role,
          os: p.os,
          password: password && password.length > 0 ? password : undefined,
          username_selector: usernameSelector,
          password_selector: passwordSelector,
          submit_selector: submitSelector,
        };
      });
      renderWebStepperDeck(this.personas);

      const req: MultiLoginRunRequest = {
        url,
        engine,
        accounts,
      };

      try {
        const res = await fetch('/api/multi-login/run', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(req),
        });

        if (!res.ok) throw new Error(await readApiError(res));
        const data: MultiLoginRunResponse = await res.json();

        data.sessions.forEach((s) => {
          const match = this.personas.find((p) => p.username === s.username);
          if (match) {
            match.status = s.status_code >= 200 && s.status_code < 400 ? 'success' : 'error';
            match.currentStep = 5;
            match.contextId = s.context_id;
            match.authenticated = s.authenticated;
            match.cookies = s.cookies;
            match.elapsedMs = s.elapsed_ms;
            match.message = s.message;
          }
        });

        renderWebStepperDeck(this.personas);
        renderPairwiseTable(this.personas);

        if (statusBadge) {
          statusBadge.textContent = `${data.successful_logins}/${data.total_accounts} Contexts Completed`;
          statusBadge.className = data.successful_logins > 0 ? 'badge badge-success' : 'badge badge-warning';
        }
        if (isolationBox) isolationBox.style.display = 'block';

        ['web-pstatus-1', 'web-pstatus-2', 'web-pstatus-3'].forEach((id, idx) => {
          const badge = document.getElementById(id);
          const p = this.personas[idx];
          if (!badge || !p) return;
          if (p.status === 'error') {
            badge.textContent = 'ERROR';
            badge.className = 'badge badge-danger';
          } else if (p.authenticated) {
            badge.textContent = 'AUTHENTICATED';
            badge.className = 'badge badge-success';
          } else {
            badge.textContent = 'VISITED';
            badge.className = 'badge badge-warning';
          }
        });
      } catch (err) {
        this.personas.forEach((p) => {
          p.status = 'error';
          p.message = (err as Error).message;
        });
        renderWebStepperDeck(this.personas);
        if (statusBadge) {
          statusBadge.textContent = (err as Error).message;
          statusBadge.className = 'badge badge-danger';
        }
      } finally {
        btnLaunch.disabled = false;
        btnLaunch.textContent = 'Launch Concurrent Sessions';
      }
    });

    btnReverify?.addEventListener('click', () => {
      renderPairwiseTable(this.personas);
    });
  }
}

document.addEventListener('DOMContentLoaded', () => {
  new SeleniumBaseWebStudio();
});
