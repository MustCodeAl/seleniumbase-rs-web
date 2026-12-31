# Design System Specification: SeleniumBase-RS Web Studio (`design.md`)

> Measured design system spec for `seleniumbase-rs-web` (`public/index.html`, `public/style.css`, `src/*.ts`). Grounded in the existing studio surfaces and upgraded for responsive navigation, verified WCAG AA contrast in both themes, and strict operational clarity.

## 1. Design Read & Dials

Reading this as: developer web studio for driving `sb_cdp` browser sessions, extracting structured web content, converting automation scripts to Rust, crawling sites, and inspecting CDP/HAR network streams, in a high-contrast dark-first developer-tool language (with a working light theme toggle), dial **ENERGY 1 / RHYTHM 2 / MOTION 1**.

- **Core job of each workspace:** configure a single live automation operation on the left, observe its real output (screenshot preview, extracted Markdown/tables, converted Rust with diagnostics, crawl frontier, or CDP/HAR stream) immediately beside it.
- **Primary focal point:** the active studio task workspace and its single primary action (`Launch Session`, `Run Step`, `Extract`, `Convert`, `Start Crawl`).
- **Identity motif:** deep slate canvas (`#0d1117`), elevated panel cards (`#161b22`), crisp `1px` borders (`#30363d`), and cobalt accent (`#1f6feb` dark / `#0969da` light) reserved for active navigation, primary buttons, and focus rings.

## 2. CSS Custom Properties (`:root`)

```css
:root {
  /* Dark Default (Developer Tooling) */
  --bg-canvas: #0d1117;
  --bg-surface: #161b22;
  --bg-subtle: #21262d;
  --bg-hover: #262c36;
  --border-default: #30363d;
  --border-muted: #21262d;

  /* Ink */
  --text-main: #f0f6fc;
  --text-muted: #8b949e;
  --text-on-accent: #ffffff;

  /* Accent (Single deliberate accent) */
  --accent-primary: #1f6feb;
  --accent-hover: #388bfd;
  --accent-subtle: #0d274c;
  --focus-ring: #58a6ff;

  /* Semantic Status (Paired with explicit label text) */
  --status-success: #238636;
  --status-success-fg: #3fb950;
  --status-success-bg: rgba(35, 134, 54, 0.16);
  --status-warning: #9e6a03;
  --status-warning-fg: #e3b341;
  --status-warning-bg: rgba(158, 106, 3, 0.16);
  --status-danger: #da3633;
  --status-danger-fg: #f85149;
  --status-danger-bg: rgba(218, 54, 51, 0.16);

  /* Typography */
  --font-sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
  --font-mono: ui-monospace, "SF Mono", Menlo, Monaco, Consolas, monospace;

  /* Radii */
  --radius-sm: 4px;
  --radius-md: 6px;
  --radius-lg: 8px;

  /* Layout & Spacing */
  --sidebar-width: 248px;
  --space-1: 4px;
  --space-2: 8px;
  --space-3: 12px;
  --space-4: 16px;
  --space-5: 20px;
  --space-6: 24px;

  /* Elevation */
  --shadow-popover: 0 8px 24px rgba(0, 0, 0, 0.4);

  /* Motion */
  --transition-ui: 120ms ease;
}

body.light-theme {
  --bg-canvas: #ffffff;
  --bg-surface: #f6f8fa;
  --bg-subtle: #eaeef2;
  --bg-hover: #dfe5eb;
  --border-default: #d0d7de;
  --border-muted: #e1e4e8;

  --text-main: #1f2328;
  --text-muted: #59636e;
  --text-on-accent: #ffffff;

  --accent-primary: #0969da;
  --accent-hover: #0550ae;
  --accent-subtle: #ddf4ff;
  --focus-ring: #0969da;

  --status-success: #1a7f37;
  --status-success-fg: #116329;
  --status-success-bg: #dafbe1;
  --status-warning: #9a6700;
  --status-warning-fg: #7d4e00;
  --status-warning-bg: #fff8c5;
  --status-danger: #cf222e;
  --status-danger-fg: #a40e26;
  --status-danger-bg: #ffebe9;

  --shadow-popover: 0 8px 24px rgba(31, 35, 40, 0.12);
}
```

> Note on light-theme muted text: `#59636e` replaces `#656d76` on `#f6f8fa` surfaces to keep normal body contrast comfortably above `5.7:1` in light mode as well as dark mode.

## 3. Verified Contrast Matrix (WCAG AA)

Every text pairing below was measured with `contrast-check.py`:

| Pairing (Foreground on Background) | Ratio | Normal Text (4.5:1) | Large Text (3.0:1) |
|---|---:|---|---|
| `#f0f6fc` on `#0d1117` (dark main text on canvas) | 17.39:1 | PASS | PASS |
| `#f0f6fc` on `#161b22` (dark main text on card) | 15.89:1 | PASS | PASS |
| `#8b949e` on `#0d1117` (dark muted text on canvas) | 6.15:1 | PASS | PASS |
| `#8b949e` on `#161b22` (dark muted text on card) | 5.62:1 | PASS | PASS |
| `#ffffff` on `#1f6feb` (dark primary CTA) | 4.63:1 | PASS | PASS |
| `#3fb950` on `#161b22` (dark success diagnostic/badge) | 6.81:1 | PASS | PASS |
| `#e3b341` on `#161b22` (dark warning diagnostic/badge) | 8.89:1 | PASS | PASS |
| `#f85149` on `#161b22` (dark error diagnostic/badge) | 5.16:1 | PASS | PASS |
| `#1f2328` on `#ffffff` (light main text on canvas) | 15.80:1 | PASS | PASS |
| `#59636e` on `#ffffff` (light muted text on canvas) | 6.11:1 | PASS | PASS |
| `#59636e` on `#f6f8fa` (light muted text on surface) | 5.74:1 | PASS | PASS |
| `#ffffff` on `#0969da` (light primary CTA) | 5.19:1 | PASS | PASS |

## 4. Layout & Workspace Architecture

1. **Application Shell (`.app-layout`):**
   - **Sidebar (`248px`):** product wordmark + version label, grouped 5-tab vertical navigation (`Browser Studio`, `Web Extractor`, `Code Converter`, `Web Crawler`, `CDP & HAR Stream`), and footer status bar showing the real active engine state from `/api/health` (single static dot, no decorative pulse).
   - **Topbar:** active view `h1` + one-line functional description on the left; `Theme` toggle (`aria-pressed`) and external `Documentation` link on the right.
2. **Five Operational Panes (Asymmetric split by task, never copy-paste card grids):**
   - **Browser Studio:** 2-column split (`1fr 1fr` on desktop) pairing Session Configuration + Interactive Step Runner on the left with the Live Viewport Screenshot Preview, active session switcher, and streaming event log on the right.
   - **Web Extractor:** source selector (URL, active session, or pasted HTML) + output mode tabs (Markdown, Tables, Metadata) + measured Token Comparison Meter comparing real HTML bytes against extracted Markdown bytes.
   - **Code Converter:** side-by-side source script editor (Python SeleniumBase / Playwright / Puppeteer) and generated Rust output with a structured `line | severity | message` diagnostics panel beneath.
   - **Web Crawler:** crawl configuration bar (start URL, max depth, bounded max pages, same-origin, sitemap toggle), real live counters (`Pages Crawled`, `Frontier Remaining`, `Sitemap URLs`), and tabular results (`URL`, `Depth`, `Status`, `Title`, `Links`).
   - **CDP & HAR Stream:** session selector, method/status/resource filters, real captured request/console tables, and clear/refresh actions.

## 5. Typography Scale

| Role | Size | Weight | Line Height | Font |
|---|---:|---:|---:|---|
| View Heading (`h1`) | `1.5rem` (`24px`) | `700` | `1.25` | `--font-sans` |
| Panel Heading (`h2`) | `1.05rem` (`16.8px`) | `600` | `1.35` | `--font-sans` |
| Body & Controls | `0.88rem` (`14px`) | `400` / `500` | `1.5` | `--font-sans` |
| Form Labels & Table Headers | `0.82rem` (`13px`) | `600` | `1.35` | `--font-sans` |
| Code Editors, Logs, Selectors, URLs | `0.82rem` (`13px`) | `400` | `1.45` | `--font-mono` |
| Badges & Metric Captions | `0.75rem` (`12px`) | `600` | `1.3` | `--font-sans` |

## 6. Component, Accessibility & State Rules

- **Interactive affordances:** every `<button>`, `<a href>`, `<select>`, and checkbox `<label>` shows `cursor: pointer`; disabled controls show `cursor: not-allowed` with `opacity: 0.6` and block clicks.
- **Focus visibility:** `:focus-visible` draws a `2px solid var(--focus-ring)` outline with `2px` offset on every button, nav item, input, select, and editor in both dark and light themes.
- **Empty, loading, and error states:**
  - Empty: explain why the view is empty and name the trigger action (e.g., `No active browser session. Launch a session on the left to inspect screenshots and logs.`).
  - Loading: mark the active button `disabled` with verb text (`Launching...`, `Converting...`, `Crawling...`) and announce updates in an `aria-live="polite"` status line.
  - Error: render backend `ApiErrorResponse` (`code`, `status`, `error`) in an explicit `role="alert"` region with a clear next step.
- **Numbers & metrics:** display only real runtime counts returned by the Axum API (`active_sessions`, `html_bytes`, `markdown_bytes`, `pages_count`, `total_bytes`); show `0` or an honest empty state before a run.
- **Motion:** `120ms ease` state transitions only; disable transitions under `@media (prefers-reduced-motion: reduce)`.

## 7. Responsive Breakpoints (3 States)

1. **Desktop (`>= 1040px`):** fixed `248px` left sidebar + 2-column split panes (`.grid-2col`) + 3-column metrics strip.
2. **Tablet / Compact Desktop (`720px` to `1039px`):** `212px` sidebar, `.grid-2col` collapses cleanly to 1 column with stacked input-over-output flow, tables stay inside horizontal scroll wrappers so the page never overflows horizontally.
3. **Mobile (`< 720px`):** sidebar collapses into an off-canvas drawer with a labeled `Menu` toggle button (`44x44px` tap target, closes on `Escape` and restores focus), `.form-row` stacks vertically, `.stats-row` stacks to 1 column, main padding drops from `28px 36px` to `16px`, and all buttons/inputs meet `44px` minimum height with `8px` gaps.

## 8. Decision Reasons (R-31)

- **Why dark default (`#0d1117`) with an explicit light theme toggle:** `seleniumbase-rs-web` is a local developer studio often kept beside terminals and IDEs; dark reduces eye strain in long sessions while light mode supports bright offices and projector demos.
- **Why flat `1px` bordered panels with zero ambient shadows:** dense editors, selector forms, and network tables read cleanly when elevation stays flat and separation comes from crisp surface steps (`#0d1117` -> `#161b22` -> `#21262d`).
- **Why a single cobalt accent (`#1f6feb` / `#0969da`):** reserves green, amber, and red strictly for live HTTP status codes, converter diagnostics, and token-savings meters.
- **Why zero external web fonts:** local system sans and monospace stacks render immediately with zero layout shift (`CLS = 0`) and work completely offline.
