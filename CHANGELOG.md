# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.20.0] - 2026-12-31

### Added

- **Web Studio redesign (`design.md`, `public/index.html`, `public/style.css`, `src/app.ts`)**: Implemented the measured `design.md` spec with accessible ARIA tablist controls, skip link, mobile drawer with `inert` + focus restoration, WCAG AA dark/light contrast, and strict TypeScript bundling.

### Changed

- **TypeScript typegen & compression cleanup (`Cargo.toml`, `src/main.rs`, `src/types.ts`, `mise.toml`)**: Migrated TypeScript binding generation from `tsync` to `specta`, dropped `compression-br` and `compression-zstd` in favor of `compression-gzip`, pinned `seleniumbase-rs` and `seleniumbase-rs-plugins` to `v0.20.0`, and added Apache-2.0 alongside MIT (`LICENSE-MIT`, `LICENSE-APACHE`).

## [0.19.0] - 2026-12-29

### Fixed

- **Session creation, focus, network log clearing, and code conversion API parity (`src/main.rs`, `src/handlers.rs`, `src/sessions.rs`, `src/app.ts`, `src/network_view.ts`)**: Completed `POST /api/sessions`, `POST /api/sessions/{id}/focus`, `DELETE /api/sessions/{id}/network`, `POST /api/importer/convert` Python-to-Rust code conversion, Fetch/XHR network filtering, and accurate Pure CDP engine labels in the Web Studio UI.
- **DNS & redirect SSRF defense (`src/validation.rs`, `src/error.rs`, `src/handlers.rs`, `src/extract.rs`, `src/crawler.rs`)**: Resolve target hostnames via `tokio::net::lookup_host` and verify every resolved IP against `LocalAccessPolicy::RestrictPrivate` before navigation, and re-validate the landed `page.url()` after navigation (returning `403 Forbidden` if redirected to a private, loopback, metadata, or non-HTTP target).
- **Session state integrity & explicit `session_id` error handling (`src/sessions.rs`, `src/handlers.rs`, `src/extract.rs`)**: Prevent `SessionManager::update_session_state` from setting a dangling `active_id` for a deleted session, return `404 session_not_found` when an explicit unknown `session_id` is passed to `/api/actions/screenshot`, `/api/actions/solve-captcha`, or `/api/actions/run`, and refresh tracked session URL/title after in-session navigations.
- **Crawler navigation HTTP status reporting (`src/crawler.rs`)**: Read the actual navigation HTTP status from `performance.getEntriesByType('navigation')[0]?.responseStatus` instead of hardcoding `200`.

### Changed

- **Migrate HTTP backend from `actix-web` to `axum` 0.8 + `tower-http` 0.6 (`Cargo.toml`, `src/main.rs`, `src/handlers.rs`, `src/error.rs`, `src/crawler.rs`, `src/sessions.rs`, `src/actions.rs`, `README.md`)**: Replaced `actix-web`, `actix-files`, and `actix-cors` with `axum` 0.8 (`{id}` path params, `DefaultBodyLimit`, `IntoResponse`, `OptionalJson` body extraction), `tower-http` 0.6 (`CorsLayer`, `CompressionLayer` with brotli/gzip/zstd, `ServeDir`), and `tokio::net::TcpListener` + `axum::serve` with Ctrl+C/SIGTERM graceful shutdown that closes active `sb_cdp` sessions; migrated offline HTTP tests to `#[tokio::test]` with `tower::ServiceExt::oneshot`.
- **Ecosystem duplicate-stack consolidation (`Cargo.toml`, `src/extract.rs`, `src/crawler.rs`, `src/importer.rs`, `src/validation.rs`, `src/sessions.rs`)**:
  - Replaced local HTML table parsing and direct `scraper` dependency in `src/extract.rs` with `seleniumbase_rs_plugin_extractor::html::extract_tables`.
  - Consolidated crawler frontier queuing, sitemap parsing, and page snapshot scripts in `src/crawler.rs` onto `seleniumbase_rs_plugin_crawler` (`RequestQueue`, `parse_sitemap_urls`, `page_snapshot_script`).
  - Delegated Python script conversion in `src/importer.rs` to `seleniumbase_rs::utilities::importer::pyconv::convert`.
  - Consolidated loopback and public IP SSRF guards in `src/validation.rs` onto `seleniumbase_rs::{is_loopback_host, is_public_ip}` and removed duplicated `UC_EVASION_INIT_SCRIPT`.
- **Release, lints & CI alignment (`0.19.0`)**: Bumped package and studio UI version to `0.19.0` (`Cargo.toml`, `package.json`, `public/index.html`, `src/network_view.ts`), set `rust-version = "1.101"`, pinned `seleniumbase-rs` to `v0.19.0` and `seleniumbase-rs-plugin-crawler` + `seleniumbase-rs-plugin-extractor` to `v0.19.1`, enabled BeautifulRust `[lints.rust]`/`[lints.clippy]` with `clippy.toml` (`max-fn-params-bools = 0`) + `rustfmt.toml` (`style_edition = "2024"`), refreshed `deny.toml`, added weekly `renovate.json`, and updated `.gitlab-ci.yml` to `mise` `v2026.12.21`, `mbx` `v2.6.1`, `mold` linker on Linux `mbx` jobs, and `UNSLOPPY_VERSION` `v0.10.1`.

## [0.18.1] - 2026-12-26

### Removed

- **Multi-Account / Multi-Login studio tab and `/api/multi-login/run` endpoint (`src/crawler.rs`, `src/handlers.rs`, `src/main.rs`, `src/app.ts`, `src/multilogin_view.ts`, `public/index.html`, `public/style.css`)**: Removed the multi-login runner and UI from Web Studio; isolated multi-profile management lives as the `tauri-profile-manager` example in `tauri-plugin-sbrs-automation`.

## [0.18.0] - 2026-12-24

### Added

- **Live `sb_cdp` Web Studio backend (`src/sessions.rs`, `src/handlers.rs`, `src/extract.rs`, `src/crawler.rs`, `src/error.rs`, `src/validation.rs`)**: Replaced stub handlers with managed `sb_cdp::Browser` session lifecycle (`/api/sessions`), CDP network and browser console/log capture (`/api/sessions/{id}/network`, `/api/network/events`), step actions, screenshot capture, CAPTCHA solving (`/api/actions/*`), live or HTML Markdown/table/metadata extraction (`/api/extract/*`), breadth-first crawling with `/sitemap.xml` discovery (`/api/crawler/start`), and concurrent isolated `BrowserContext` multi-login runs (`/api/multi-login/run`).
- **SSRF & path confinement controls (`src/validation.rs`)**: Blocked private, loopback, and non-HTTP(S) target URLs by default (opt-in via `SB_WEB_ALLOW_LOCAL_URLS`), confined screenshot output to `latest_logs/`, and added `SB_WEB_HOST` / `SB_WEB_PORT` bind configuration.
- **Modular TypeScript studio views (`src/studio_panels.ts`, `src/sessions_view.ts`, `src/network_view.ts`, `src/multilogin_view.ts`, `src/utils.ts`, `public/index.html`)**: Added active session management, crawler scope/sitemap controls, live console/log stream with JSONL and HAR 1.2 export, and configurable multi-login credentials and selectors.
- **Offline unit and HTTP endpoint tests (`src/main.rs`)**: Added unit and Actix-Web test coverage for bind address parsing, SSRF URL validation, screenshot path confinement, HTML extraction, session/network/importer routes, UC vs. CDP launch options, sitemap XML parsing, and CDP log event extraction.

### Changed

- **Sync with `seleniumbase-rs` `0.18.0` and `seleniumbase-rs-plugins` `0.16.0` (`Cargo.toml`, `Cargo.lock`, `package.json`, `public/index.html`, `README.md`)**: Bumped package and studio UI versions to `0.18.0`, updated `seleniumbase-rs` to `0.18.0` and `seleniumbase-rs-plugin-extractor` to `0.16.0`, dropped unused `rand`, and added `base64`, `scraper`, and `url`.
- **Migrate static verification to `unsloppy` `v0.6.0` (`unsloppy.toml`, `mise.toml`, `.gitlab-ci.yml`, `.gitignore`)**: Replaced standalone `deslop` / `cargo-deslopfy` config (`deslopfy.toml`), mise tasks, and GitLab CI job with `unsloppy` `v0.6.0`.
