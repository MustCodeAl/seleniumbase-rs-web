//! Real `sb_cdp` BFS web crawler and concurrent isolated `BrowserContext` multi-login runner.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use actix_web::http::StatusCode;
use seleniumbase_rs::sb_cdp::{Browser, Page};
use seleniumbase_rs::tokio::sync::Semaphore;
use seleniumbase_rs::tokio::task::JoinSet;
use tracing::warn;
use url::Url;

use crate::error::ApiError;
use crate::sessions::{
    BrowserVisibility, EngineMode, close_browser_logged, launch_browser_with_persona,
    resolve_persona,
};
use crate::validation::{is_same_origin, validate_public_http_url};
use crate::{CookieView, CrawledPage, MultiLoginAccountRequest, MultiLoginSessionResult};

pub const MAX_CRAWL_PAGES: usize = 20;
pub const MAX_CRAWL_DEPTH: usize = 5;
pub const MAX_MULTI_LOGIN_ACCOUNTS: usize = 10;
const MULTI_LOGIN_CONCURRENCY: usize = 4;
const LOGIN_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OriginScope {
    SameOriginOnly,
    AnyPublicOrigin,
}

impl OriginScope {
    pub fn from_flag(same_origin: Option<bool>) -> Self {
        if same_origin.unwrap_or(true) {
            Self::SameOriginOnly
        } else {
            Self::AnyPublicOrigin
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SitemapDiscovery {
    Enabled,
    Disabled,
}

impl SitemapDiscovery {
    pub fn from_flag(use_sitemap: Option<bool>) -> Self {
        if use_sitemap.unwrap_or(false) {
            Self::Enabled
        } else {
            Self::Disabled
        }
    }
}

#[derive(Debug)]
pub struct CrawlOutcome {
    pub pages: Vec<CrawledPage>,
    pub frontier_remaining: usize,
    pub sitemap_urls_discovered: usize,
}

/// Extracts candidate URLs from `<loc>...</loc>` elements in sitemap XML (or Chrome XML-viewer HTML).
pub fn extract_sitemap_locs(raw: &str) -> Vec<String> {
    let mut locs = Vec::new();
    let mut rest = raw;
    while let Some(open_idx) = rest.find("<loc>") {
        let after_open = &rest[open_idx + 5..];
        let Some(close_idx) = after_open.find("</loc>") else {
            break;
        };
        let value = after_open[..close_idx].trim();
        if !value.is_empty() {
            locs.push(value.to_owned());
        }
        rest = &after_open[close_idx + 6..];
    }
    locs
}

fn filter_public_candidate(
    raw_url: &str,
    seed_url: &Url,
    origin_scope: OriginScope,
) -> Option<Url> {
    let mut candidate = match validate_public_http_url(raw_url) {
        Ok(url) => url,
        Err(err) => {
            tracing::debug!("Skipping non-public link {raw_url}: {err}");
            return None;
        }
    };
    candidate.set_fragment(None);
    if origin_scope == OriginScope::SameOriginOnly && !is_same_origin(seed_url, &candidate) {
        return None;
    }
    Some(candidate)
}

async fn discover_sitemap_urls(
    page: &Page,
    seed_url: &Url,
    origin_scope: OriginScope,
    max_enqueue: usize,
    visited: &mut HashSet<String>,
    queue: &mut VecDeque<(Url, usize)>,
) -> usize {
    let Ok(mut sitemap_url) = seed_url.join("/sitemap.xml") else {
        return 0;
    };
    sitemap_url.set_fragment(None);
    let Ok(valid_sitemap) = validate_public_http_url(sitemap_url.as_str()) else {
        return 0;
    };

    if let Err(err) = page.goto(valid_sitemap.as_str()).await {
        tracing::debug!("Sitemap probe skipped for {valid_sitemap}: {err}");
        return 0;
    }

    let dom_locs: Vec<String> = page
        .evaluate_as(
            "Array.from(document.querySelectorAll('loc')).map(el => (el.textContent || '').trim()).filter(Boolean)",
        )
        .await
        .unwrap_or_default();

    let raw_locs = if dom_locs.is_empty() {
        page.content()
            .await
            .map(|html| extract_sitemap_locs(&html))
            .unwrap_or_default()
    } else {
        dom_locs
    };

    let mut discovered = 0usize;
    for raw in raw_locs {
        if visited.len() >= max_enqueue {
            break;
        }
        let Some(candidate) = filter_public_candidate(&raw, seed_url, origin_scope) else {
            continue;
        };
        if visited.insert(candidate.as_str().to_owned()) {
            queue.push_back((candidate, 1));
            discovered += 1;
        }
    }
    discovered
}

pub async fn run_bfs_crawl(
    mut seed_url: Url,
    max_depth: usize,
    max_pages: usize,
    origin_scope: OriginScope,
    sitemap_discovery: SitemapDiscovery,
) -> Result<CrawlOutcome, ApiError> {
    seed_url.set_fragment(None);
    let capped_depth = max_depth.min(MAX_CRAWL_DEPTH);
    let capped_pages = max_pages.clamp(1, MAX_CRAWL_PAGES);
    let max_queue_budget = capped_pages * 4;

    let (browser, _) =
        launch_browser_with_persona(BrowserVisibility::Headless, EngineMode::Cdp, None, None)
            .await?;

    let crawl_result = async {
        let page = browser.default_page().await.map_err(|err| {
            ApiError::bad_gateway("cdp_page_failed", "Failed to acquire crawler page", err)
        })?;

        let mut queue = VecDeque::from([(seed_url.clone(), 0usize)]);
        let mut visited = HashSet::from([seed_url.as_str().to_owned()]);
        let mut pages = Vec::new();

        let sitemap_urls_discovered =
            if sitemap_discovery == SitemapDiscovery::Enabled && capped_depth >= 1 {
                discover_sitemap_urls(
                    &page,
                    &seed_url,
                    origin_scope,
                    max_queue_budget,
                    &mut visited,
                    &mut queue,
                )
                .await
            } else {
                0
            };

        while let Some((current_url, depth)) = queue.pop_front() {
            if pages.len() >= capped_pages {
                break;
            }

            if let Err(err) = page.goto(current_url.as_str()).await {
                if pages.is_empty() {
                    return Err(ApiError::bad_gateway(
                        "crawler_failed",
                        format!("Failed to crawl seed URL {current_url}"),
                        err,
                    ));
                }
                warn!("Skipping unreachable link {current_url}: {err}");
                continue;
            }

            let final_url = page
                .url()
                .await
                .unwrap_or_else(|_| current_url.as_str().to_owned());
            let title = page.title().await.unwrap_or_default();

            let raw_links: Vec<String> = match page
                .evaluate_as("Array.from(document.querySelectorAll('a[href]')).map(a => a.href)")
                .await
            {
                Ok(links) => links,
                Err(err) => {
                    warn!("Failed to extract links from {final_url}: {err}");
                    Vec::new()
                }
            };

            let valid_children: Vec<Url> = raw_links
                .iter()
                .filter_map(|raw_href| filter_public_candidate(raw_href, &seed_url, origin_scope))
                .collect();

            let links_count = valid_children.len();
            if depth < capped_depth {
                for candidate in valid_children {
                    if visited.len() >= max_queue_budget {
                        break;
                    }
                    if visited.insert(candidate.as_str().to_owned()) {
                        queue.push_back((candidate, depth + 1));
                    }
                }
            }

            pages.push(CrawledPage {
                url: final_url,
                depth,
                title,
                links_count,
                status: StatusCode::OK.as_u16(),
            });
        }

        let frontier_remaining = queue.len();
        Ok(CrawlOutcome {
            pages,
            frontier_remaining,
            sitemap_urls_discovered,
        })
    }
    .await;

    close_browser_logged(&browser, "start_crawler").await;
    crawl_result
}

pub async fn run_multi_login_contexts(
    target_url: Url,
    engine: EngineMode,
    accounts: Vec<MultiLoginAccountRequest>,
) -> Result<Vec<MultiLoginSessionResult>, ApiError> {
    let (browser, _) =
        launch_browser_with_persona(BrowserVisibility::Headless, engine, None, None).await?;

    let semaphore = Arc::new(Semaphore::new(MULTI_LOGIN_CONCURRENCY));
    let mut join_set = JoinSet::new();

    for (idx, acc) in accounts.iter().cloned().enumerate() {
        let permit = Arc::clone(&semaphore);
        let browser_handle = browser.clone();
        let url_clone = target_url.clone();
        join_set.spawn(async move {
            let _guard = permit.acquire_owned().await;
            let result = run_account_in_context(browser_handle, url_clone, acc).await;
            (idx, result)
        });
    }

    let mut indexed_results = Vec::with_capacity(accounts.len());
    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok(item) => indexed_results.push(item),
            Err(err) => warn!("Multi-login worker task failed: {err}"),
        }
    }
    indexed_results.sort_by_key(|(idx, _)| *idx);

    close_browser_logged(&browser, "run_multi_login").await;
    Ok(indexed_results.into_iter().map(|(_, res)| res).collect())
}

async fn run_account_in_context(
    browser: Browser,
    target_url: Url,
    acc: MultiLoginAccountRequest,
) -> MultiLoginSessionResult {
    let started = Instant::now();
    let context = match browser.new_context().await {
        Ok(ctx) => ctx,
        Err(err) => {
            return MultiLoginSessionResult {
                username: acc.username,
                role: acc.role,
                os: acc.os,
                context_id: String::new(),
                authenticated: false,
                status_code: StatusCode::BAD_GATEWAY.as_u16(),
                cookies: Vec::new(),
                elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                message: format!("Failed to create BrowserContext: {err}"),
            };
        }
    };

    let context_id = context.id().to_owned();
    let persona = resolve_persona(Some(&acc.os));

    let outcome = async {
        let page = context
            .new_page_at(target_url.as_str())
            .await
            .map_err(|err| {
                ApiError::bad_gateway(
                    "context_page_failed",
                    format!("Failed to open page in context {context_id}"),
                    err,
                )
            })?;

        if let Err(err) = page
            .emulation()
            .user_agent(persona.user_agent, Some(persona.platform))
            .await
        {
            warn!("Failed to apply persona UA in context {context_id}: {err}");
        }

        let login_outcome = try_submit_login_form(&page, &acc).await?;
        let raw_cookies = page.cookies().all().await.map_err(|err| {
            ApiError::bad_gateway("cookie_read_failed", "Cookie inspection failed", err)
        })?;

        let cookies: Vec<CookieView> = raw_cookies
            .into_iter()
            .map(|c| CookieView {
                name: c.name,
                value: c.value,
                domain: c.domain,
                path: c.path,
            })
            .collect();

        let (authenticated, msg) = match login_outcome {
            LoginSubmitOutcome::Submitted => (
                true,
                format!("Submitted credentials in isolated context {context_id}"),
            ),
            LoginSubmitOutcome::NoPasswordProvided => (
                false,
                format!(
                    "visited (no password provided) in isolated context {context_id} ({} cookie(s))",
                    cookies.len()
                ),
            ),
            LoginSubmitOutcome::FormNotFound => (
                false,
                format!(
                    "visited (login form not found) in isolated context {context_id} ({} cookie(s))",
                    cookies.len()
                ),
            ),
        };

        Ok::<(bool, Vec<CookieView>, String), ApiError>((authenticated, cookies, msg))
    }
    .await;

    if let Err(err) = context.dispose().await {
        warn!("Failed to dispose BrowserContext {context_id}: {err}");
    }
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);

    match outcome {
        Ok((authenticated, cookies, message)) => MultiLoginSessionResult {
            username: acc.username,
            role: acc.role,
            os: acc.os,
            context_id,
            authenticated,
            status_code: StatusCode::OK.as_u16(),
            cookies,
            elapsed_ms,
            message,
        },
        Err(err) => MultiLoginSessionResult {
            username: acc.username,
            role: acc.role,
            os: acc.os,
            context_id,
            authenticated: false,
            status_code: StatusCode::BAD_GATEWAY.as_u16(),
            cookies: Vec::new(),
            elapsed_ms,
            message: err.to_string(),
        },
    }
}

enum LoginSubmitOutcome {
    Submitted,
    NoPasswordProvided,
    FormNotFound,
}

async fn try_submit_login_form(
    page: &Page,
    acc: &MultiLoginAccountRequest,
) -> Result<LoginSubmitOutcome, ApiError> {
    let Some(password) = acc.password.as_deref().filter(|p| !p.is_empty()) else {
        return Ok(LoginSubmitOutcome::NoPasswordProvided);
    };

    let user_sel = match acc.username_selector.as_deref().filter(|s| !s.is_empty()) {
        Some(sel) => Some(sel.to_owned()),
        None => {
            first_existing_selector(
                page,
                &[
                    "#username",
                    "input[name='username']",
                    "input[type='email']",
                    "input[name='user']",
                ],
            )
            .await
        }
    };
    let pass_sel = match acc.password_selector.as_deref().filter(|s| !s.is_empty()) {
        Some(sel) => Some(sel.to_owned()),
        None => first_existing_selector(page, &["#password", "input[type='password']"]).await,
    };

    let (Some(u_sel), Some(p_sel)) = (user_sel, pass_sel) else {
        return Ok(LoginSubmitOutcome::FormNotFound);
    };

    page.locator(&u_sel)
        .with_timeout(LOGIN_PROBE_TIMEOUT)
        .fill(&acc.username)
        .await
        .map_err(|err| ApiError::bad_gateway("login_fill_failed", "Username fill failed", err))?;
    page.locator(&p_sel)
        .with_timeout(LOGIN_PROBE_TIMEOUT)
        .fill(password)
        .await
        .map_err(|err| ApiError::bad_gateway("login_fill_failed", "Password fill failed", err))?;

    let submit_sel = match acc.submit_selector.as_deref().filter(|s| !s.is_empty()) {
        Some(sel) => Some(sel.to_owned()),
        None => {
            first_existing_selector(
                page,
                &["#log-in", "button[type='submit']", "input[type='submit']"],
            )
            .await
        }
    };

    if let Some(s_sel) = submit_sel {
        page.locator(&s_sel)
            .with_timeout(LOGIN_PROBE_TIMEOUT)
            .click()
            .await
            .map_err(|err| {
                ApiError::bad_gateway("login_submit_failed", "Submit click failed", err)
            })?;
        return Ok(LoginSubmitOutcome::Submitted);
    }

    Ok(LoginSubmitOutcome::FormNotFound)
}

async fn first_existing_selector(page: &Page, candidates: &[&str]) -> Option<String> {
    for candidate in candidates {
        if page.locator(*candidate).exists().await.unwrap_or(false) {
            return Some((*candidate).to_owned());
        }
    }
    None
}
