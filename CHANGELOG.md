# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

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
