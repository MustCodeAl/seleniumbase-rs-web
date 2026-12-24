//! HTML extraction helpers powered by `seleniumbase-rs-plugin-extractor` and `scraper`.

use scraper::{Html, Selector};
use seleniumbase_rs_plugin_extractor::html::{PageMetadata, TableData, html_to_markdown};
use serde::Serialize;

use crate::ExtractRequest;
use crate::error::ApiError;
use crate::sessions::{
    BrowserVisibility, EngineMode, SessionManager, close_browser_logged,
    launch_browser_with_persona,
};
use crate::validation::validate_public_http_url;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExtractedTable {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Resolves HTML directly from the request payload or by loading `payload.url` over `sb_cdp`.
pub async fn resolve_extract_html(
    sessions: &SessionManager,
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

    let url = validate_public_http_url(raw_url)?;

    if let Some(session_id) = payload
        .session_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let Some(session) = sessions.resolve_session(Some(session_id)).await else {
            return Err(ApiError::not_found(
                "session_not_found",
                format!("Session '{session_id}' was not found"),
            ));
        };
        session.page.goto(url.as_str()).await.map_err(|err| {
            ApiError::bad_gateway(
                "navigation_failed",
                format!("Failed to navigate to {url}"),
                err,
            )
        })?;
        return session.page.content().await.map_err(|err| {
            ApiError::bad_gateway("cdp_content_failed", "Failed to read page HTML", err)
        });
    }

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

/// Parses every `<table>` in `html` using `scraper` and `TableData::from_html`.
pub fn tables_from_html(html: &str) -> Vec<ExtractedTable> {
    let Ok(table_sel) = Selector::parse("table") else {
        return Vec::new();
    };
    let document = Html::parse_document(html);
    let mut tables = Vec::new();

    for table_el in document.select(&table_sel) {
        let fragment = table_el.html();
        if let Ok(parsed) = TableData::from_html(&fragment) {
            let headers = parsed.headers().to_vec();
            let rows = parsed.rows().to_vec();
            if !headers.is_empty() || !rows.is_empty() {
                tables.push(ExtractedTable { headers, rows });
            }
        }
    }

    tables
}

/// Extracts structured HTML `<head>` metadata via `PageMetadata::from_html`.
pub fn metadata_from_html(html: &str) -> PageMetadata {
    PageMetadata::from_html(html)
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
