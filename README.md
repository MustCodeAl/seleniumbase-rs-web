# seleniumbase-rs-web

Web front end and interactive automation studio for [seleniumbase-rs](https://github.com/MustCodeAl/seleniumbase-rs). Provides an Axum HTTP API server backed by `sb_cdp`, `utilities::importer`, `seleniumbase-rs-plugin-crawler`, and `seleniumbase-rs-plugin-extractor`, plus a TypeScript UI for live session management, step execution, HTML extraction, crawling, and network inspection.

## Setup

Requires Rust 1.101+ and [Bun](https://bun.sh/) (which bundles `src/app.ts` into gitignored `public/app.js` at build time; no compiled `.js` files are committed).

```bash
# Backend
cargo build --release

# Frontend
bun install
bun run build
```

## Running

```bash
cargo run --release
```

The server binds to `http://127.0.0.1:8080` by default and serves static assets from `./public`.

### Environment Variables

| Variable | Default | Description |
|----------|---------|-------------|
| `SB_WEB_HOST` | `127.0.0.1` | Bind host address |
| `SB_WEB_PORT` | `8080` | Bind TCP port (`1`–`65535`) |
| `SB_WEB_ALLOW_LOCAL_URLS` | `false` | Set to `1` or `true` to allow loopback/private/local target URLs (disabled by default for SSRF protection) |

## API

| Method | Path | Description |
|--------|------|-------------|
| `GET` | `/api/health` | Server health, engine status, and active session count |
| `GET` | `/api/sessions` | List active managed `sb_cdp` browser sessions |
| `POST` | `/api/sessions` | Launch a new managed `sb_cdp` browser session |
| `DELETE` | `/api/sessions/{id}` | Close and remove a managed session |
| `POST` | `/api/sessions/{id}/focus` | Focus an active managed session |
| `GET` | `/api/sessions/{id}/network` | Fetch captured CDP network events for a session |
| `DELETE` | `/api/sessions/{id}/network` | Clear captured CDP network and log telemetry for a session |
| `GET` | `/api/network/events` | Fetch captured CDP network events for the active (or `?session_id=`) session |
| `POST` | `/api/importer/convert` | Convert Python Selenium/SeleniumBase, Playwright, or Puppeteer scripts to Rust |
| `POST` | `/api/extract/markdown` | Convert HTML or a live `sb_cdp` page to LLM-ready Markdown |
| `POST` | `/api/extract/tables` | Parse `<table>` elements from HTML or a live `sb_cdp` page |
| `POST` | `/api/extract/metadata` | Extract `<head>`, OpenGraph, and Twitter metadata from HTML or a live `sb_cdp` page |
| `POST` | `/api/actions/run` | Launch or reuse a managed `sb_cdp` session, navigate, and run a selector step action |
| `POST` | `/api/actions/screenshot` | Capture a PNG screenshot into `latest_logs/` and return base64 preview data |
| `POST` | `/api/actions/solve-captcha` | Run `Page::solve_captcha_with` on the active session or target URL |
| `POST` | `/api/crawler/start` | Breadth-first `sb_cdp` crawl (bounded `max_pages` <= 20, optional `same_origin`) |

## Development

```bash
# Regenerate TypeScript API types from src/main.rs via specta
mise run types

# Type-check and build frontend assets into public/
bun run typecheck
bun run build

# Format and static hygiene checks
rustfmt --edition 2024 --check src/*.rs
unsloppy check --severity error
```

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.
