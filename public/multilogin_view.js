// Rendering helpers for the Multi-Account Sessions Orchestrator tab.
import { escapeHtml } from './utils.js';
export function createDefaultPersonas() {
    return [
        {
            id: 'p1',
            name: 'Alice Admin',
            role: 'ADMIN',
            username: 'alice_admin',
            os: 'Windows 11',
            engine: 'Pure CDP',
            status: 'idle',
            currentStep: 0,
            contextId: null,
            authenticated: false,
            cookies: [],
            elapsedMs: 0,
            message: '',
        },
        {
            id: 'p2',
            name: 'Bob Auditor',
            role: 'AUDITOR',
            username: 'bob_auditor',
            os: 'macOS Sonoma',
            engine: 'Pure CDP',
            status: 'idle',
            currentStep: 0,
            contextId: null,
            authenticated: false,
            cookies: [],
            elapsedMs: 0,
            message: '',
        },
        {
            id: 'p3',
            name: 'Carol Operator',
            role: 'OPERATOR',
            username: 'carol_operator',
            os: 'Linux Ubuntu',
            engine: 'Pure CDP',
            status: 'idle',
            currentStep: 0,
            contextId: null,
            authenticated: false,
            cookies: [],
            elapsedMs: 0,
            message: '',
        },
    ];
}
export function renderWebStepperDeck(personas) {
    const deck = document.getElementById('web-stepper-deck');
    if (!deck)
        return;
    const stepLabels = ['Lease', 'Fingerprint', 'Navigate', 'Credentials', 'Isolated'];
    deck.innerHTML = personas
        .map((p) => {
        let badgeClass = 'badge';
        let badgeText = 'IDLE';
        if (p.status === 'running') {
            badgeClass = 'badge badge-warning';
            badgeText = 'EXECUTING';
        }
        else if (p.status === 'success') {
            badgeClass = p.authenticated ? 'badge badge-success' : 'badge badge-warning';
            badgeText = p.authenticated ? 'AUTHENTICATED' : 'VISITED';
        }
        else if (p.status === 'error') {
            badgeClass = 'badge badge-danger';
            badgeText = 'ERROR';
        }
        const stepperHtml = stepLabels
            .map((label, idx) => {
            const stepNum = idx + 1;
            let stepClass = 'stepper-step';
            if (p.currentStep > stepNum)
                stepClass += ' completed';
            else if (p.currentStep === stepNum)
                stepClass += ' active';
            return `<div class="${stepClass}">${label}</div>`;
        })
            .join('');
        return `
      <div class="web-persona-card">
        <div class="web-persona-header">
          <div class="web-persona-title">
            <strong>${escapeHtml(p.name)}</strong>
            <span class="badge" style="font-size: 0.68rem;">${escapeHtml(p.role)}</span>
          </div>
          <span class="${badgeClass}">${badgeText}</span>
        </div>

        <div class="stepper-bar">
          ${stepperHtml}
        </div>

        <div class="web-telemetry-meta font-mono">
          <div>
            <strong>Context ID</strong>
            ${escapeHtml(p.contextId || 'Pending...')}
          </div>
          <div>
            <strong>Cookies</strong>
            ${p.contextId ? `${p.cookies.length} captured (${p.elapsedMs}ms)` : '--'}
          </div>
          <div>
            <strong>Status</strong>
            ${escapeHtml(p.message || '--')}
          </div>
        </div>
      </div>`;
    })
        .join('');
}
export function renderPairwiseTable(personas) {
    const tbody = document.getElementById('web-isolation-tbody');
    if (!tbody || personas.length < 3)
        return;
    const pairs = [
        { a: personas[0], b: personas[1] },
        { a: personas[0], b: personas[2] },
        { a: personas[1], b: personas[2] },
    ];
    tbody.innerHTML = pairs
        .map(({ a, b }) => {
        const aTokens = new Set(a.cookies.map((c) => `${c.name}=${c.value}`));
        const shared = b.cookies.filter((c) => aTokens.has(`${c.name}=${c.value}`));
        const distinctContexts = Boolean(a.contextId && b.contextId && a.contextId !== b.contextId);
        const verdict = !distinctContexts
            ? '<span class="badge">Pending Contexts</span>'
            : shared.length === 0
                ? '<span class="verdict-pass">PASS — Distinct BrowserContexts (0 shared cookies)</span>'
                : '<span class="badge badge-danger">FAIL — Shared cookie detected</span>';
        return `
      <tr>
        <td><strong>${escapeHtml(a.name)}</strong> ↔ <strong>${escapeHtml(b.name)}</strong></td>
        <td>${escapeHtml(a.contextId || 'none')} ↔ ${escapeHtml(b.contextId || 'none')}</td>
        <td>${a.cookies.length} / ${b.cookies.length}</td>
        <td><span class="badge ${shared.length === 0 ? 'badge-success' : 'badge-danger'}">${shared.length} shared</span></td>
        <td>${verdict}</td>
      </tr>`;
    })
        .join('');
}
