//! Real `sb_cdp` BFS web crawler backed by `seleniumbase-rs-plugin-crawler` primitives
//! (`RequestQueue`, `CrawlRequest`, `EnqueueStrategy`, `parse_sitemap_urls`, and `page_snapshot_script`).

use std::collections::HashSet;

use seleniumbase_rs::sb_cdp::Page;
use seleniumbase_rs::tokio::sync::Semaphore;
use seleniumbase_rs_plugin_crawler::{
    CrawlRequest, EnqueueStrategy, MAX_LINKS_LIMIT, RequestQueue, page_snapshot_script,
    parse_sitemap_urls,
};
use serde::Deserialize;
use tracing::warn;
use url::Url;

use crate::CrawledPage;
use crate::error::ApiError;
use crate::sessions::{
    BrowserVisibility, EngineMode, acquire_ad_hoc_browser_permit, close_browser_logged,
    launch_browser_with_persona,
};
use crate::validation::{
    LocalAccessPolicy, local_access_policy_from_env, validate_http_url_with_policy,
    verify_resolved_host,
};

pub const MAX_CRAWL_PAGES: usize = 20;
pub const MAX_CRAWL_DEPTH: usize = 5;

#[derive(Debug, Deserialize)]
struct PageSnapshot {
    url: String,
    title: String,
    status: Option<u64>,
    links: Vec<String>,
}

struct HostVerificationCache {
    policy: LocalAccessPolicy,
    verified_hosts: HashSet<String>,
}

impl HostVerificationCache {
    fn from_env() -> Self {
        Self {
            policy: local_access_policy_from_env(),
            verified_hosts: HashSet::new(),
        }
    }

    fn host_key(url: &Url) -> Option<String> {
        url.host_str().map(str::to_ascii_lowercase)
    }

    async fn verify_target(&mut self, raw: &str) -> Result<Url, ApiError> {
        let parsed = validate_http_url_with_policy(raw, self.policy)?;
        if self.policy == LocalAccessPolicy::RestrictPrivate
            && let Some(host_key) = Self::host_key(&parsed)
            && !self.verified_hosts.contains(&host_key)
        {
            verify_resolved_host(&parsed, self.policy).await?;
            self.verified_hosts.insert(host_key);
        }
        Ok(parsed)
    }

    async fn verify_post_navigation(
        &mut self,
        raw_final_url: &str,
        expected_host: Option<&str>,
    ) -> Result<Url, ApiError> {
        let parsed = validate_http_url_with_policy(raw_final_url, self.policy).map_err(|err| {
            ApiError::forbidden_with_source(
                "restricted_redirect",
                "Navigation redirected to a restricted target",
                err,
            )
        })?;
        if self.policy == LocalAccessPolicy::RestrictPrivate
            && let Some(landed_host) = Self::host_key(&parsed)
            && expected_host != Some(landed_host.as_str())
            && !self.verified_hosts.contains(&landed_host)
        {
            verify_resolved_host(&parsed, self.policy)
                .await
                .map_err(|err| match err {
                    ApiError::Forbidden { .. } => err,
                    other => ApiError::forbidden_with_source(
                        "restricted_redirect",
                        "Navigation redirected to an unverified target",
                        other,
                    ),
                })?;
            self.verified_hosts.insert(landed_host);
        }
        Ok(parsed)
    }
}

pub fn parse_navigation_status(raw: Option<u64>) -> u16 {
    raw.and_then(|code| u16::try_from(code).ok())
        .filter(|&code| (100..=599).contains(&code))
        .unwrap_or(0)
}

async fn navigate_and_snapshot(
    page: &Page,
    target: &str,
    snapshot_script: &str,
    host_cache: &mut HostVerificationCache,
) -> Result<PageSnapshot, ApiError> {
    let resolved = host_cache.verify_target(target).await?;
    let expected_host = HostVerificationCache::host_key(&resolved);
    page.goto(resolved.as_str()).await.map_err(|err| {
        ApiError::bad_gateway(
            "crawler_failed",
            format!("Failed to crawl URL {resolved}"),
            err,
        )
    })?;
    let snapshot: PageSnapshot = page.evaluate_as(snapshot_script).await.map_err(|err| {
        ApiError::bad_gateway(
            "crawler_failed",
            format!("Failed to inspect landed page for {resolved}"),
            err,
        )
    })?;
    host_cache
        .verify_post_navigation(&snapshot.url, expected_host.as_deref())
        .await?;
    Ok(snapshot)
}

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

    const fn enqueue_strategy(self) -> EnqueueStrategy {
        match self {
            Self::SameOriginOnly => EnqueueStrategy::SameOrigin,
            Self::AnyPublicOrigin => EnqueueStrategy::All,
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

/// Extracts candidate URLs from `<loc>...</loc>` elements in sitemap XML using
/// `seleniumbase-rs-plugin-crawler::parse_sitemap_urls`.
pub fn extract_sitemap_locs(raw: &str) -> Vec<String> {
    parse_sitemap_urls(raw)
}

fn filter_public_candidate(
    raw_url: &str,
    seed_url: &Url,
    origin_scope: OriginScope,
    policy: LocalAccessPolicy,
    depth: usize,
) -> Option<CrawlRequest> {
    let mut candidate = match validate_http_url_with_policy(raw_url, policy) {
        Ok(url) => url,
        Err(err) => {
            tracing::debug!("Skipping non-public link {raw_url}: {err}");
            return None;
        }
    };
    candidate.set_fragment(None);
    let candidate_str = candidate.as_str();
    if !origin_scope
        .enqueue_strategy()
        .matches(seed_url.as_str(), candidate_str)
    {
        return None;
    }
    CrawlRequest::new(candidate_str)
        .ok()
        .map(|req| req.with_depth(depth))
}

struct SitemapCrawlScope<'a> {
    seed_url: &'a Url,
    origin_scope: OriginScope,
    max_enqueue: usize,
}

async fn discover_sitemap_urls(
    page: &Page,
    scope: &SitemapCrawlScope<'_>,
    host_cache: &mut HostVerificationCache,
    queue: &mut RequestQueue,
) -> usize {
    let Ok(mut sitemap_url) = scope.seed_url.join("/sitemap.xml") else {
        return 0;
    };
    sitemap_url.set_fragment(None);
    let Ok(valid_sitemap) = host_cache.verify_target(sitemap_url.as_str()).await else {
        return 0;
    };
    let expected_host = HostVerificationCache::host_key(&valid_sitemap);

    if let Err(err) = page.goto(valid_sitemap.as_str()).await {
        tracing::debug!("Sitemap probe skipped for {valid_sitemap}: {err}");
        return 0;
    }
    let Ok(landed_sitemap) = page.url().await else {
        return 0;
    };
    if let Err(err) = host_cache
        .verify_post_navigation(&landed_sitemap, expected_host.as_deref())
        .await
    {
        warn!("Sitemap probe aborted due to restricted redirect to {landed_sitemap}: {err}");
        return 0;
    }

    let dom_locs: Vec<String> = page
        .evaluate_as(
            "Array.from(document.querySelectorAll('loc')).map(el => (el.textContent || '').trim()).filter(Boolean)",
        )
        .await
        .unwrap_or_default();

    let raw_locs = if dom_locs.is_empty() {
        match page.content().await {
            Ok(html) => extract_sitemap_locs(&html),
            Err(_) => Vec::new(),
        }
    } else {
        dom_locs
    };

    let mut discovered = 0usize;
    for raw in raw_locs {
        let total_known = queue.pending_count() + queue.handled_count() + queue.in_progress_count();
        if total_known >= scope.max_enqueue {
            break;
        }
        let Some(request) = filter_public_candidate(
            &raw,
            scope.seed_url,
            scope.origin_scope,
            host_cache.policy,
            1,
        ) else {
            continue;
        };
        if queue.add_request(request) {
            discovered += 1;
        }
    }
    discovered
}

async fn crawl_frontier(
    page: &Page,
    seed_url: &Url,
    capped_depth: usize,
    capped_pages: usize,
    origin_scope: OriginScope,
    sitemap_discovery: SitemapDiscovery,
) -> Result<CrawlOutcome, ApiError> {
    let max_queue_budget = capped_pages.saturating_mul(4);
    let mut queue = RequestQueue::new();
    let seed_request = CrawlRequest::new(seed_url.as_str())
        .map_err(|err| {
            ApiError::bad_request_with_source("invalid_url", "Invalid crawl seed URL", err)
        })?
        .with_depth(0);
    queue.add_request(seed_request);

    let snapshot_script = page_snapshot_script(MAX_LINKS_LIMIT);
    let mut pages = Vec::new();
    let mut host_cache = HostVerificationCache::from_env();

    let sitemap_urls_discovered =
        if sitemap_discovery == SitemapDiscovery::Enabled && capped_depth >= 1 {
            let scope = SitemapCrawlScope {
                seed_url,
                origin_scope,
                max_enqueue: max_queue_budget,
            };
            discover_sitemap_urls(page, &scope, &mut host_cache, &mut queue).await
        } else {
            0
        };

    while let Some(request) = queue.fetch_next_request() {
        if pages.len() >= capped_pages {
            break;
        }

        let snapshot = match navigate_and_snapshot(
            page,
            &request.url,
            &snapshot_script,
            &mut host_cache,
        )
        .await
        {
            Ok(snapshot) => {
                queue.mark_request_as_handled(&request.unique_key);
                snapshot
            }
            Err(err) => {
                queue.mark_request_as_handled(&request.unique_key);
                if pages.is_empty() {
                    return Err(err);
                }
                warn!(
                    "Skipping unreachable or restricted link {}: {err}",
                    request.url
                );
                continue;
            }
        };
        let status = parse_navigation_status(snapshot.status);

        let valid_children: Vec<CrawlRequest> = snapshot
            .links
            .iter()
            .filter_map(|raw_href| {
                filter_public_candidate(
                    raw_href,
                    seed_url,
                    origin_scope,
                    host_cache.policy,
                    request.depth + 1,
                )
            })
            .collect();

        let links_count = valid_children.len();
        if request.depth < capped_depth {
            for candidate in valid_children {
                let total_known =
                    queue.pending_count() + queue.handled_count() + queue.in_progress_count();
                if total_known >= max_queue_budget {
                    break;
                }
                queue.add_request(candidate);
            }
        }

        pages.push(CrawledPage {
            url: snapshot.url,
            depth: request.depth,
            title: snapshot.title,
            links_count,
            status,
        });
    }

    let frontier_remaining = queue.pending_count();
    Ok(CrawlOutcome {
        pages,
        frontier_remaining,
        sitemap_urls_discovered,
    })
}

pub async fn run_bfs_crawl(
    mut seed_url: Url,
    max_depth: usize,
    max_pages: usize,
    origin_scope: OriginScope,
    sitemap_discovery: SitemapDiscovery,
    ad_hoc_browser_permits: &Semaphore,
) -> Result<CrawlOutcome, ApiError> {
    seed_url.set_fragment(None);
    let capped_depth = max_depth.min(MAX_CRAWL_DEPTH);
    let capped_pages = max_pages.clamp(1, MAX_CRAWL_PAGES);
    let _permit = acquire_ad_hoc_browser_permit(ad_hoc_browser_permits).await?;

    let (browser, _) =
        launch_browser_with_persona(BrowserVisibility::Headless, EngineMode::Cdp, None, None)
            .await?;

    let crawl_result = match browser.default_page().await {
        Ok(page) => {
            crawl_frontier(
                &page,
                &seed_url,
                capped_depth,
                capped_pages,
                origin_scope,
                sitemap_discovery,
            )
            .await
        }
        Err(err) => Err(ApiError::bad_gateway(
            "cdp_page_failed",
            "Failed to acquire crawler page",
            err,
        )),
    };

    close_browser_logged(&browser, "start_crawler").await;
    crawl_result
}
