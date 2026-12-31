// Web Studio controller; API types are generated from src/main.rs via specta.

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
  ClearNetworkResponse,
  CreateSessionRequest,
  DeleteSessionResponse,
  FocusSessionResponse,
  LogEventView,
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

  private networkPollTimer: number | null = null;
  private networkPollController: AbortController | null = null;

  constructor() {
    this.initNavigation();
    this.initStudio();
    initExtractorPanel();
    initConverterPanel();
    initCrawlerPanel();
    this.initNetwork();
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
        this.focusSession(id).catch((err) => {
          this.logStudio(`[SESSION ERROR] ${(err as Error).message}`);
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

  private async focusSession(sessionId: string): Promise<void> {
    const res = await fetch(`/api/sessions/${encodeURIComponent(sessionId)}/focus`, {
      method: 'POST',
    });
    if (!res.ok) throw new Error(await readApiError(res));
    const data: FocusSessionResponse = await res.json();
    this.state.activeSessionId = data.id;
    this.state.isSessionActive = true;
    await this.refreshSessions();
    await this.refreshNetwork(true);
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

  private initDrawer(): { closeOnTabSelect: () => void } {
    const sidebar = document.getElementById('studio-sidebar');
    const backdrop = document.getElementById('drawer-backdrop');
    const menuBtn = document.getElementById('btn-mobile-menu') as HTMLButtonElement | null;
    const closeBtn = document.getElementById('btn-drawer-close') as HTMLButtonElement | null;
    const mainContent = document.getElementById('main-content');
    const mobileQuery = window.matchMedia('(max-width: 719px)');
    let isDrawerOpen = false;

    const syncViewport = (): void => {
      if (!sidebar) return;
      if (!mobileQuery.matches) {
        isDrawerOpen = false;
        sidebar.classList.remove('is-open');
        sidebar.removeAttribute('role');
        sidebar.removeAttribute('aria-modal');
        sidebar.inert = false;
        if (mainContent) mainContent.inert = false;
        if (backdrop) backdrop.hidden = true;
        document.body.classList.remove('drawer-open');
        menuBtn?.setAttribute('aria-expanded', 'false');
        return;
      }
      sidebar.inert = !isDrawerOpen;
      if (mainContent) mainContent.inert = isDrawerOpen;
    };

    const openDrawer = (): void => {
      if (!mobileQuery.matches || !sidebar || isDrawerOpen) return;
      isDrawerOpen = true;
      sidebar.inert = false;
      sidebar.setAttribute('role', 'dialog');
      sidebar.setAttribute('aria-modal', 'true');
      sidebar.classList.add('is-open');
      if (mainContent) mainContent.inert = true;
      if (backdrop) backdrop.hidden = false;
      document.body.classList.add('drawer-open');
      menuBtn?.setAttribute('aria-expanded', 'true');
      const focusTarget =
        closeBtn ??
        sidebar.querySelector<HTMLElement>('.nav-item[aria-selected="true"]') ??
        sidebar.querySelector<HTMLElement>('.nav-item');
      focusTarget?.focus();
    };

    const closeDrawer = (restoreFocus: boolean): void => {
      if (!sidebar || !isDrawerOpen) return;
      isDrawerOpen = false;
      sidebar.classList.remove('is-open');
      sidebar.removeAttribute('role');
      sidebar.removeAttribute('aria-modal');
      sidebar.inert = mobileQuery.matches;
      if (mainContent) mainContent.inert = false;
      if (backdrop) backdrop.hidden = true;
      document.body.classList.remove('drawer-open');
      menuBtn?.setAttribute('aria-expanded', 'false');
      if (restoreFocus) {
        menuBtn?.focus();
      } else if (mobileQuery.matches) {
        mainContent?.focus();
      }
    };

    menuBtn?.addEventListener('click', () => {
      if (isDrawerOpen) {
        closeDrawer(true);
      } else {
        openDrawer();
      }
    });
    closeBtn?.addEventListener('click', () => closeDrawer(true));
    backdrop?.addEventListener('click', () => closeDrawer(true));
    document.addEventListener('keydown', (event: KeyboardEvent) => {
      if (event.key === 'Escape' && isDrawerOpen) {
        event.preventDefault();
        closeDrawer(true);
      }
    });
    mobileQuery.addEventListener('change', syncViewport);
    syncViewport();

    return { closeOnTabSelect: () => closeDrawer(false) };
  }

  private initNavigation(): void {
    const drawer = this.initDrawer();
    const navItems = Array.from(document.querySelectorAll<HTMLButtonElement>('.nav-item'));
    const tabPanes = Array.from(document.querySelectorAll<HTMLElement>('.tab-pane'));
    const tabHeading = document.getElementById('tab-heading');
    const tabSubtitle = document.getElementById('tab-subtitle');

    const headings: Record<string, { title: string; subtitle: string }> = {
      studio: {
        title: 'Browser Studio',
        subtitle: 'Visual browser automation and interactive step execution.',
      },
      extractor: {
        title: 'Web Extractor',
        subtitle: 'Extract compact Markdown, structured tables, and metadata directly from live web pages.',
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
        title: 'CDP Streaming & HAR Inspector',
        subtitle: 'Live CDP network events captured during active browser sessions.',
      },
    };

    const activateTab = (btn: HTMLButtonElement, closeMobileDrawer: boolean): void => {
      const target = btn.getAttribute('data-tab');
      if (!target) return;

      navItems.forEach((b) => {
        const isSelected = b === btn;
        b.classList.toggle('active', isSelected);
        b.setAttribute('aria-selected', String(isSelected));
        b.tabIndex = isSelected ? 0 : -1;
      });

      tabPanes.forEach((p) => {
        const isActivePane = p.id === `pane-${target}`;
        p.classList.toggle('active', isActivePane);
        p.hidden = !isActivePane;
      });

      this.state.currentTab = target;
      if (headings[target] && tabHeading && tabSubtitle) {
        tabHeading.textContent = headings[target].title;
        tabSubtitle.textContent = headings[target].subtitle;
        document.title = `${headings[target].title} | SeleniumBase-RS Studio`;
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
      if (closeMobileDrawer) {
        drawer.closeOnTabSelect();
      }
    };

    navItems.forEach((btn, index) => {
      btn.addEventListener('click', () => activateTab(btn, true));
      btn.addEventListener('keydown', (event: KeyboardEvent) => {
        let nextIndex: number | null = null;
        if (event.key === 'ArrowDown' || event.key === 'ArrowRight') {
          nextIndex = (index + 1) % navItems.length;
        } else if (event.key === 'ArrowUp' || event.key === 'ArrowLeft') {
          nextIndex = (index - 1 + navItems.length) % navItems.length;
        } else if (event.key === 'Home') {
          nextIndex = 0;
        } else if (event.key === 'End') {
          nextIndex = navItems.length - 1;
        }
        if (nextIndex === null) return;
        event.preventDefault();
        const nextBtn = navItems[nextIndex];
        if (nextBtn) {
          activateTab(nextBtn, false);
          nextBtn.focus();
        }
      });
    });

    const themeToggle = document.getElementById('btn-theme-toggle');
    if (themeToggle) {
      themeToggle.setAttribute('aria-pressed', String(document.body.classList.contains('light-theme')));
      themeToggle.addEventListener('click', () => {
        const isLight = document.body.classList.toggle('light-theme');
        themeToggle.setAttribute('aria-pressed', String(isLight));
      });
    }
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

      const req: CreateSessionRequest = { url, engine, persona, headless, proxy };
      const startedAt = performance.now();

      try {
        const res = await fetch('/api/sessions', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(req),
        });

        if (!res.ok) throw new Error(await readApiError(res));
        const data: SessionSummary = await res.json();
        const elapsedMs = Math.round(performance.now() - startedAt);
        const landedUrl = data.current_url || url;

        this.state.activeSessionId = data.id;
        this.state.isSessionActive = true;
        this.logStudio(
          `[SESSION] ${data.id} ready (${elapsedMs}ms): "${data.title || landedUrl}"`
        );
        if (viewportStatus) {
          viewportStatus.textContent = 'Active';
          viewportStatus.className = 'badge badge-success';
        }

        if (viewportPreview) {
          viewportPreview.innerHTML = `
            <div style="width: 100%; height: 100%; display: flex; flex-direction: column; background: #090d13;">
              <div style="display: flex; align-items: center; gap: 8px; padding: 6px 12px; background: #161b22; border-bottom: 1px solid #30363d; font-size: 0.75rem; font-family: ui-monospace, monospace;">
                <span style="color: #3fb950; font-weight: 600;">${escapeHtml(data.id)}</span>
                <span style="color: #8b949e;">${escapeHtml(landedUrl)}</span>
                <span style="margin-left: auto; color: #8b949e;">${elapsedMs}ms</span>
              </div>
              <div style="flex-grow: 1; padding: 18px; color: #f0f6fc; overflow: auto;">
                <h3 style="margin-bottom: 8px; color: #58a6ff;">${escapeHtml(data.title || 'Live Browser Session')}</h3>
                <p style="font-size: 0.82rem; color: #8b949e;">Session ${escapeHtml(data.id)} (${escapeHtml(data.engine.toUpperCase())}, ${escapeHtml(data.persona)}) launched.</p>
                <p style="font-size: 0.78rem; color: #8b949e; margin-top: 8px;">Capture a screenshot to render the live viewport PNG frame.</p>
              </div>
            </div>`;
        }

        await this.refreshSessions();
        await this.refreshNetwork(true);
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

    btnClear?.addEventListener('click', async () => {
      const activeId = this.state.activeSessionId;
      if (activeId) {
        try {
          const res = await fetch(`/api/sessions/${encodeURIComponent(activeId)}/network`, {
            method: 'DELETE',
          });
          if (!res.ok) throw new Error(await readApiError(res));
          const cleared: ClearNetworkResponse = await res.json();
          if (cleared.cleared) {
            this.logStudio(`[NETWORK] Cleared telemetry for ${cleared.id}`);
          }
        } catch (err) {
          this.logStudio(`[NETWORK ERROR] ${(err as Error).message}`);
          return;
        }
      }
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
}

document.addEventListener('DOMContentLoaded', () => {
  new SeleniumBaseWebStudio();
});
