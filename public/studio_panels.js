// Panel initializers for AI Web Extractor, Code Converter, and Web Crawler tabs.
import { escapeHtml, readApiError } from './utils.js';
function copyWithFeedback(button, text, idleLabel) {
    if (!button || !text)
        return;
    navigator.clipboard
        .writeText(text)
        .then(() => {
        button.textContent = 'Copied!';
        setTimeout(() => {
            button.textContent = idleLabel;
        }, 1500);
    })
        .catch(() => {
        button.textContent = 'Copy Failed';
        setTimeout(() => {
            button.textContent = idleLabel;
        }, 1500);
    });
}
export function initExtractorPanel() {
    const urlInput = document.getElementById('extract-url');
    const btnMarkdown = document.getElementById('btn-extract-markdown');
    const btnTable = document.getElementById('btn-extract-table');
    const btnMeta = document.getElementById('btn-extract-metadata');
    const mdOutput = document.getElementById('markdown-output');
    const jsonOutput = document.getElementById('structured-output');
    const btnCopyMd = document.getElementById('btn-copy-markdown');
    const btnCopyJson = document.getElementById('btn-copy-json');
    const tokensRaw = document.getElementById('tokens-raw');
    const tokensMd = document.getElementById('tokens-md');
    const tokensSaved = document.getElementById('tokens-saved');
    const tokensCost = document.getElementById('tokens-cost');
    const tokenMeterBox = document.getElementById('token-meter-box');
    const tokenRatioLabel = document.getElementById('token-ratio-label');
    const tokenBarRetained = document.getElementById('token-bar-retained');
    const tokenBarSaved = document.getElementById('token-bar-saved');
    const handleExtract = async (mode) => {
        const url = urlInput?.value.trim() || 'https://en.wikipedia.org/wiki/Rust_(programming_language)';
        if (mdOutput)
            mdOutput.textContent = 'Extracting live DOM via sb_cdp and seleniumbase-rs-plugin-extractor...';
        if (jsonOutput)
            jsonOutput.textContent = 'Parsing DOM nodes...';
        const req = { url };
        try {
            const res = await fetch(`/api/extract/${mode}`, {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify(req),
            });
            if (!res.ok)
                throw new Error(await readApiError(res));
            const data = await res.json();
            const mdText = data.markdown || '';
            if (mdOutput)
                mdOutput.textContent = mdText;
            if (jsonOutput) {
                const structured = mode === 'metadata' ? (data.metadata ?? {}) : data.tables;
                jsonOutput.textContent = JSON.stringify(structured, null, 2);
            }
            const rawTokens = Math.max(1, Math.round(data.html_bytes / 4));
            const mdTokens = Math.max(1, Math.round((data.markdown_bytes || mdText.length) / 4));
            const savedPct = Math.max(0, Math.min(99, Math.round(((rawTokens - mdTokens) / rawTokens) * 100)));
            const retainedPct = 100 - savedPct;
            if (tokensRaw)
                tokensRaw.textContent = `~${rawTokens.toLocaleString()} tokens`;
            if (tokensMd)
                tokensMd.textContent = `~${mdTokens.toLocaleString()} tokens`;
            if (tokensSaved)
                tokensSaved.textContent = `${savedPct}% reduction`;
            if (tokensCost) {
                const rawCost = (rawTokens / 1_000_000) * 2.5;
                const mdCost = (mdTokens / 1_000_000) * 2.5;
                tokensCost.textContent = `$${rawCost.toFixed(4)} → $${mdCost.toFixed(4)} / run`;
            }
            if (tokenMeterBox)
                tokenMeterBox.style.display = 'block';
            if (tokenRatioLabel)
                tokenRatioLabel.textContent = `${retainedPct}% Retained / ${savedPct}% Pruned`;
            if (tokenBarRetained)
                tokenBarRetained.style.width = `${retainedPct}%`;
            if (tokenBarSaved)
                tokenBarSaved.style.width = `${savedPct}%`;
        }
        catch (err) {
            if (mdOutput)
                mdOutput.textContent = `Error: ${err.message}`;
            if (jsonOutput)
                jsonOutput.textContent = `Error: ${err.message}`;
        }
    };
    btnMarkdown?.addEventListener('click', () => {
        handleExtract('markdown').catch((err) => {
            if (mdOutput)
                mdOutput.textContent = `Error: ${err.message}`;
        });
    });
    btnTable?.addEventListener('click', () => {
        handleExtract('tables').catch((err) => {
            if (jsonOutput)
                jsonOutput.textContent = `Error: ${err.message}`;
        });
    });
    btnMeta?.addEventListener('click', () => {
        handleExtract('metadata').catch((err) => {
            if (jsonOutput)
                jsonOutput.textContent = `Error: ${err.message}`;
        });
    });
    btnCopyMd?.addEventListener('click', () => copyWithFeedback(btnCopyMd, mdOutput?.textContent, 'Copy Markdown'));
    btnCopyJson?.addEventListener('click', () => copyWithFeedback(btnCopyJson, jsonOutput?.textContent, 'Copy JSON'));
}
const CONVERTER_TEMPLATES = {
    'sb-basecase': {
        lang: 'python',
        code: `from seleniumbase import BaseCase

class ShopTest(BaseCase):
    def test_cart_checkout(self):
        self.open("https://shop.example.com")
        self.type("#search", "mechanical keyboard")
        self.click("button[type='submit']")
        self.assert_text("Mechanical Keyboard", ".product-title")
        self.click(".add-to-cart")
        self.assert_text("1 Item in Cart", "#cart-badge")`,
    },
    'sb-uc': {
        lang: 'python',
        code: `from seleniumbase import BaseCase

class TurnstileTest(BaseCase):
    def test_bypass_turnstile(self):
        self.uc_open("https://nowsecure.nl")
        self.uc_gui_click_captcha()
        self.assert_text("OH YEAH, you passed!", "h1")`,
    },
    'pw-basic': {
        lang: 'playwright-ts',
        code: `import { test, expect } from '@playwright/test';

test('navigate and verify text', async ({ page }) => {
  await page.goto('https://nowsecure.nl');
  await expect(page.locator('h1')).toHaveText('OH YEAH');
  await page.locator('#demo-btn').click();
});`,
    },
    'pup-basic': {
        lang: 'puppeteer',
        code: `const puppeteer = require('puppeteer');

(async () => {
  const browser = await puppeteer.launch();
  const page = await browser.newPage();
  await page.goto('https://example.com');
  const title = await page.title();
  await page.screenshot({ path: 'example.png' });
  await browser.close();
})();`,
    },
};
export function initConverterPanel() {
    const input = document.getElementById('converter-input');
    const output = document.getElementById('converter-output');
    const langSelect = document.getElementById('converter-lang');
    const templateSelect = document.getElementById('converter-template');
    const btnConvert = document.getElementById('btn-run-convert');
    const btnCopy = document.getElementById('btn-copy-rust');
    const diagCard = document.getElementById('diagnostics-card');
    const diagList = document.getElementById('diagnostics-list');
    templateSelect?.addEventListener('change', () => {
        const selected = templateSelect.value;
        if (selected && CONVERTER_TEMPLATES[selected] && input) {
            input.value = CONVERTER_TEMPLATES[selected].code;
            if (langSelect)
                langSelect.value = CONVERTER_TEMPLATES[selected].lang;
        }
    });
    btnConvert?.addEventListener('click', async () => {
        const source = input?.value || '';
        if (!source.trim())
            return;
        const language = langSelect?.value || 'python';
        if (btnConvert)
            btnConvert.textContent = 'Converting...';
        const req = { source, language, test_name: 'converted_test' };
        try {
            const res = await fetch('/api/importer/convert', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify(req),
            });
            if (!res.ok)
                throw new Error(await readApiError(res));
            const data = await res.json();
            if (output)
                output.value = data.rust;
            if (diagCard && diagList) {
                if (data.diagnostics && data.diagnostics.length > 0) {
                    diagCard.style.display = 'block';
                    diagList.innerHTML = data.diagnostics
                        .map((d) => `
              <div class="diagnostic-item">
                <span class="diagnostic-line">Line ${d.line}</span>
                <span class="diagnostic-severity ${escapeHtml(d.severity)}">[${escapeHtml(d.severity)}]</span>
                <span class="diagnostic-msg">${escapeHtml(d.message)}</span>
              </div>`)
                        .join('');
                }
                else {
                    diagCard.style.display = 'block';
                    diagList.innerHTML =
                        '<div class="diagnostic-item"><span class="diagnostic-msg" style="color: #3fb950;">Conversion completed cleanly with 0 warnings.</span></div>';
                }
            }
        }
        catch (err) {
            if (output)
                output.value = `// Conversion Error:\n// ${err.message}`;
        }
        finally {
            if (btnConvert)
                btnConvert.textContent = 'Convert Code';
        }
    });
    btnCopy?.addEventListener('click', () => copyWithFeedback(btnCopy, output?.value, 'Copy Rust'));
}
export function initCrawlerPanel() {
    const urlInput = document.getElementById('crawler-start-url');
    const depthInput = document.getElementById('crawler-max-depth');
    const maxPagesInput = document.getElementById('crawler-max-pages');
    const sameOriginCheck = document.getElementById('crawler-same-origin');
    const useSitemapCheck = document.getElementById('crawler-use-sitemap');
    const btnStart = document.getElementById('btn-start-crawl');
    const statPages = document.getElementById('stat-pages');
    const statFrontier = document.getElementById('stat-frontier');
    const statStatus = document.getElementById('stat-status');
    const crawlTbody = document.getElementById('crawl-tbody');
    btnStart?.addEventListener('click', async () => {
        const url = urlInput?.value.trim() || 'https://seleniumbase.io';
        const parsedDepth = parseInt(depthInput?.value || '2', 10);
        const maxDepth = Number.isFinite(parsedDepth) ? Math.min(5, Math.max(1, parsedDepth)) : 2;
        const parsedPages = parseInt(maxPagesInput?.value || '20', 10);
        const maxPages = Number.isFinite(parsedPages) ? Math.min(20, Math.max(1, parsedPages)) : 20;
        const sameOrigin = sameOriginCheck?.checked ?? true;
        const useSitemap = useSitemapCheck?.checked ?? true;
        if (statStatus)
            statStatus.textContent = 'Crawling...';
        if (btnStart) {
            btnStart.disabled = true;
            btnStart.textContent = 'Running...';
        }
        const req = {
            url,
            max_depth: maxDepth,
            max_pages: maxPages,
            same_origin: sameOrigin,
            use_sitemap: useSitemap,
        };
        try {
            const res = await fetch('/api/crawler/start', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify(req),
            });
            if (!res.ok)
                throw new Error(await readApiError(res));
            const data = await res.json();
            if (statPages)
                statPages.textContent = String(data.pages_count);
            if (statFrontier)
                statFrontier.textContent = String(data.frontier_remaining);
            if (statStatus) {
                statStatus.textContent =
                    data.sitemap_urls_discovered > 0 ? `Finished (${data.sitemap_urls_discovered} sitemap)` : 'Finished';
            }
            if (crawlTbody) {
                crawlTbody.innerHTML = data.pages
                    .map((page) => `
            <tr>
              <td><span class="badge badge-success">${page.status} OK</span></td>
              <td class="font-mono">${escapeHtml(page.url)}</td>
              <td>${page.depth}</td>
              <td>${escapeHtml(page.title || '(untitled)')} (${page.links_count} links)</td>
            </tr>`)
                    .join('');
            }
        }
        catch (err) {
            if (statStatus)
                statStatus.textContent = 'Error';
            if (crawlTbody) {
                crawlTbody.innerHTML = `<tr><td colspan="4" class="text-center">${escapeHtml(err.message)}</td></tr>`;
            }
        }
        finally {
            if (btnStart) {
                btnStart.disabled = false;
                btnStart.textContent = 'Start Crawl';
            }
        }
    });
}
