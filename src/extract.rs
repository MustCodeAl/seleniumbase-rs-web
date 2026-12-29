//! HTML extraction helpers powered by `seleniumbase-rs-plugin-extractor`.

use seleniumbase_rs::tokio;
use seleniumbase_rs::tokio::sync::Semaphore;
use seleniumbase_rs_plugin_extractor::html::{PageMetadata, extract_tables, html_to_markdown};
use serde::Serialize;

use crate::ExtractRequest;
use crate::error::ApiError;
use crate::sessions::{
    BrowserVisibility, EngineMode, SessionManager, acquire_ad_hoc_browser_permit,
    close_browser_logged, launch_browser_with_persona,
};
use crate::validation::{validate_post_navigation_url, validate_public_http_url_resolved};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExtractedTable {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Resolves HTML directly from the request payload or by loading `payload.url` over `sb_cdp`.
pub async fn resolve_extract_html(
    sessions: &SessionManager,
    ad_hoc_browser_permits: &Semaphore,
    payload: &ExtractRequest,
) -> Result<String, ApiError> {
    if let Some(html) = payload.html.as_deref()
        && !html.trim().is_empty()
    {
        return Ok(html.to_owned());
    }

    let Some(raw_url) = payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    else {
        return Err(ApiError::bad_request(
            "missing_input",
            "Provide either non-empty 'html' or 'url'",
        ));
    };

    if let Some(session_id) = payload
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let Some(session) = sessions.resolve_session(Some(session_id)).await else {
            return Err(ApiError::not_found(
                "session_not_found",
                format!("Session '{session_id}' was not found"),
            ));
        };
        let url = validate_public_http_url_resolved(raw_url).await?;
        session.page.goto(url.as_str()).await.map_err(|err| {
            ApiError::bad_gateway(
                "navigation_failed",
                format!("Failed to navigate to {url}"),
                err,
            )
        })?;
        let final_url = session.page.url().await.map_err(|err| {
            ApiError::bad_gateway(
                "navigation_failed",
                "Failed to verify post-navigation URL",
                err,
            )
        })?;
        validate_post_navigation_url(&final_url).await?;
        let title = session.page.title().await.unwrap_or_default();
        sessions
            .update_session_state(&session.id, final_url, title)
            .await;
        return session.page.content().await.map_err(|err| {
            ApiError::bad_gateway("cdp_content_failed", "Failed to read page HTML", err)
        });
    }

    let url = validate_public_http_url_resolved(raw_url).await?;
    let _permit = acquire_ad_hoc_browser_permit(ad_hoc_browser_permits).await?;

    let (browser, _) =
        launch_browser_with_persona(BrowserVisibility::Headless, EngineMode::Cdp, None, None)
            .await?;
    let outcome = async {
        let page = browser.default_page().await.map_err(|err| {
            ApiError::bad_gateway("cdp_page_failed", "Failed to acquire page", err)
        })?;
        page.goto(url.as_str()).await.map_err(|err| {
            ApiError::bad_gateway(
                "navigation_failed",
                format!("Failed to navigate to {url}"),
                err,
            )
        })?;
        let final_url = page.url().await.map_err(|err| {
            ApiError::bad_gateway(
                "navigation_failed",
                "Failed to verify post-navigation URL",
                err,
            )
        })?;
        validate_post_navigation_url(&final_url).await?;
        page.content().await.map_err(|err| {
            ApiError::bad_gateway("cdp_content_failed", "Failed to read page HTML", err)
        })
    }
    .await;

    close_browser_logged(&browser, "extract").await;
    outcome
}

/// Converts HTML to LLM-ready Markdown via `seleniumbase-rs-plugin-extractor`.
pub fn markdown_from_html(html: &str) -> String {
    html_to_markdown(html)
}

/// Extracts every non-empty `<table>` in `html` via `seleniumbase-rs-plugin-extractor`.
pub fn tables_from_html(html: &str) -> Vec<ExtractedTable> {
    extract_tables(html)
        .into_iter()
        .map(|table| {
            let (headers, rows) = table.into_parts();
            ExtractedTable { headers, rows }
        })
        .collect()
}

/// Extracts structured HTML `<head>` metadata via `PageMetadata::from_html`.
pub fn metadata_from_html(html: &str) -> PageMetadata {
    PageMetadata::from_html(html)
}

/// Offloads synchronous Markdown + HTML table parsing to a blocking worker thread.
pub async fn extract_markdown_and_tables_async(
    html: String,
) -> Result<(String, Vec<ExtractedTable>), ApiError> {
    tokio::task::spawn_blocking(move || {
        let markdown = markdown_from_html(&html);
        let tables = tables_from_html(&html);
        (markdown, tables)
    })
    .await
    .map_err(|err| ApiError::bad_gateway("extract_failed", "HTML extraction task failed", err))
}

/// Offloads synchronous HTML table parsing to a blocking worker thread.
pub async fn extract_tables_async(html: String) -> Result<Vec<ExtractedTable>, ApiError> {
    tokio::task::spawn_blocking(move || tables_from_html(&html))
        .await
        .map_err(|err| ApiError::bad_gateway("extract_failed", "Table extraction task failed", err))
}

/// Offloads synchronous HTML metadata extraction to a blocking worker thread.
pub async fn extract_metadata_async(html: String) -> Result<(PageMetadata, String), ApiError> {
    tokio::task::spawn_blocking(move || {
        let meta = metadata_from_html(&html);
        let markdown = format_metadata_markdown(&meta);
        (meta, markdown)
    })
    .await
    .map_err(|err| ApiError::bad_gateway("extract_failed", "Metadata extraction task failed", err))
}

/// Formats extracted metadata into a concise Markdown summary.
pub fn format_metadata_markdown(meta: &PageMetadata) -> String {
    let mut lines = vec!["# Page Metadata".to_owned(), String::new()];
    push_meta_line(&mut lines, "Title", meta.title.as_deref());
    push_meta_line(&mut lines, "Description", meta.description.as_deref());
    push_meta_line(&mut lines, "Canonical URL", meta.canonical_url.as_deref());
    push_meta_line(&mut lines, "Author", meta.author.as_deref());
    push_meta_line(&mut lines, "Language", meta.language.as_deref());
    push_meta_line(&mut lines, "Charset", meta.charset.as_deref());
    push_meta_line(&mut lines, "OG Title", meta.og_title.as_deref());
    push_meta_line(&mut lines, "OG Description", meta.og_description.as_deref());
    push_meta_line(&mut lines, "OG Image", meta.og_image.as_deref());
    push_meta_line(&mut lines, "Twitter Card", meta.twitter_card.as_deref());
    if !meta.keywords.is_empty() {
        lines.push(format!("- **Keywords**: {}", meta.keywords.join(", ")));
    }
    if lines.len() == 2 {
        lines.push("No standard `<head>` metadata tags found.".to_owned());
    }
    lines.join("\n")
}

fn push_meta_line(lines: &mut Vec<String>, label: &str, value: Option<&str>) {
    if let Some(val) = value.filter(|v| !v.is_empty()) {
        lines.push(format!("- **{label}**: {val}"));
    }
}
