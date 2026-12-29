//! Axum HTTP route handlers backed by `sb_cdp`, `utilities::importer`, and `seleniumbase-rs-plugin-extractor`.

use std::time::Instant;

use axum::body::Bytes;
use axum::extract::{FromRequest, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::actions::execute_page_action;
use crate::crawler::{MAX_CRAWL_PAGES, OriginScope, SitemapDiscovery, run_bfs_crawl};
use crate::error::ApiError;
use crate::extract::{
    extract_markdown_and_tables_async, extract_metadata_async, extract_tables_async,
    resolve_extract_html,
};
use crate::importer::convert_code;
use crate::sessions::{
    BrowserVisibility, EngineMode, ManagedSession, NewSessionRegistration,
    acquire_ad_hoc_browser_permit, close_browser_logged, launch_browser_with_persona,
    spawn_network_listener,
};
use crate::validation::{
    confine_screenshot_path, validate_post_navigation_url, validate_public_http_url_resolved,
};
use crate::{
    ActionRunRequest, ActionRunResponse, AppState, ClearNetworkResponse, ConvertRequest,
    CrawlerRequest, CrawlerResponse, CreateSessionRequest, DeleteSessionResponse, ExtractRequest,
    ExtractResponse, FocusSessionResponse, HealthResponse, LogEventView, MetadataView,
    NetworkEventView, NetworkEventsResponse, ScreenshotRequest, ScreenshotResponse,
    SessionListResponse, SessionSummary, SolveCaptchaRequest, SolveCaptchaResponse, TableView,
};
use seleniumbase_rs::sb_cdp::{Page, SolveOptions};
use seleniumbase_rs::tokio;

/// Extracts an optional JSON request body, treating empty or whitespace-only bodies as `None`.
#[derive(Debug)]
pub struct OptionalJson<T>(pub Option<T>);

impl<S, T> FromRequest<S> for OptionalJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = Bytes::from_request(req, state)
            .await
            .map_err(IntoResponse::into_response)?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(Self(None));
        }
        serde_json::from_slice::<T>(&bytes)
            .map(|value| Self(Some(value)))
            .map_err(|err| {
                ApiError::bad_request_with_source("invalid_json", "Invalid JSON request body", err)
                    .into_response()
            })
    }
}

pub fn api_router() -> Router<AppState> {
    Router::new()
        .route("/api/health", get(health_check))
        .route("/api/sessions", get(list_sessions).post(create_session))
        .route("/api/sessions/{id}", delete(delete_session))
        .route("/api/sessions/{id}/focus", post(focus_session))
        .route(
            "/api/sessions/{id}/network",
            get(get_session_network).delete(clear_session_network),
        )
        .route("/api/network/events", get(get_active_network))
        .route(
            "/api/importer/convert",
            post(|Json(payload): Json<ConvertRequest>| async move { convert_code(payload) }),
        )
        .route("/api/extract/markdown", post(extract_markdown))
        .route("/api/extract/tables", post(extract_tables))
        .route("/api/extract/metadata", post(extract_metadata))
        .route("/api/actions/run", post(run_action))
        .route("/api/actions/screenshot", post(capture_screenshot))
        .route("/api/actions/solve-captcha", post(solve_captcha))
        .route("/api/crawler/start", post(start_crawler))
}

async fn health_check(State(state): State<AppState>) -> Json<HealthResponse> {
    let active_sessions = state.sessions.count().await;
    let active_session_id = state.sessions.active_id().await;
    Json(HealthResponse {
        status: "ok".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        engine: "sb_cdp".to_owned(),
        active_sessions,
        active_session_id,
    })
}

async fn list_sessions(State(state): State<AppState>) -> Json<SessionListResponse> {
    let (active_session_id, items) = state.sessions.list_summaries().await;
    Json(SessionListResponse {
        active_session_id,
        sessions: items.into_iter().map(SessionSummary::from).collect(),
    })
}

async fn resolve_requested_session(
    sessions: &crate::sessions::SessionManager,
    raw_id: Option<&str>,
) -> Result<Option<ManagedSession>, ApiError> {
    let explicit_id = raw_id.map(str::trim).filter(|id| !id.is_empty());
    match explicit_id {
        Some(id) => match sessions.resolve_session(Some(id)).await {
            Some(session) => Ok(Some(session)),
            None => Err(ApiError::not_found(
                "session_not_found",
                format!("Session '{id}' was not found"),
            )),
        },
        None => Ok(sessions.resolve_session(None).await),
    }
}

async fn navigate_and_verify(
    page: &Page,
    url: &url::Url,
    context: &str,
) -> Result<String, ApiError> {
    page.goto(url.as_str())
        .await
        .map_err(|err| ApiError::bad_gateway("navigation_failed", context, err))?;
    let final_url = page.url().await.map_err(|err| {
        ApiError::bad_gateway(
            "navigation_failed",
            "Failed to verify post-navigation URL",
            err,
        )
    })?;
    validate_post_navigation_url(&final_url).await?;
    Ok(final_url)
}

async fn navigate_session_and_sync(
    state: &AppState,
    session: &ManagedSession,
    url: &url::Url,
    context: &str,
) -> Result<(String, String), ApiError> {
    let final_url = navigate_and_verify(&session.page, url, context).await?;
    let title = session.page.title().await.unwrap_or_default();
    state
        .sessions
        .update_session_state(&session.id, final_url.clone(), title.clone())
        .await;
    Ok((final_url, title))
}

async fn create_session(
    State(state): State<AppState>,
    Json(payload): Json<CreateSessionRequest>,
) -> Result<(StatusCode, Json<SessionSummary>), ApiError> {
    let engine = EngineMode::parse(payload.engine.as_deref())?;
    let target_url = match payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(raw) => Some(validate_public_http_url_resolved(raw).await?),
        None => None,
    };

    let visibility = BrowserVisibility::from_headless_flag(payload.headless);
    let (browser, persona) = launch_browser_with_persona(
        visibility,
        engine,
        payload.persona.as_deref(),
        payload.proxy.as_deref(),
    )
    .await?;

    let page = match browser.default_page().await {
        Ok(page) => page,
        Err(err) => {
            close_browser_logged(&browser, "create_session default_page").await;
            return Err(ApiError::bad_gateway(
                "cdp_page_failed",
                "Failed to acquire default page",
                err,
            ));
        }
    };

    let telemetry = spawn_network_listener(&page).await;

    let current_url = if let Some(url) = target_url {
        match navigate_and_verify(&page, &url, &format!("Navigation failed for {url}")).await {
            Ok(landed_url) => landed_url,
            Err(err) => {
                close_browser_logged(&browser, "create_session goto").await;
                return Err(err);
            }
        }
    } else {
        page.url().await.unwrap_or_default()
    };
    let title = page.title().await.unwrap_or_default();

    let summary = state
        .sessions
        .register_session(NewSessionRegistration {
            engine,
            persona: persona.key.to_owned(),
            visibility,
            browser,
            page,
            current_url,
            title,
            telemetry,
        })
        .await;

    Ok((StatusCode::CREATED, Json(SessionSummary::from(summary))))
}

async fn delete_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeleteSessionResponse>, ApiError> {
    if state.sessions.close_session(&id).await? {
        Ok(Json(DeleteSessionResponse { closed: true, id }))
    } else {
        Err(ApiError::not_found(
            "session_not_found",
            format!("Session '{id}' was not found"),
        ))
    }
}

async fn focus_session(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<FocusSessionResponse>, ApiError> {
    if state.sessions.focus_session(&id).await {
        Ok(Json(FocusSessionResponse { focused: true, id }))
    } else {
        Err(ApiError::not_found(
            "session_not_found",
            format!("Session '{id}' was not found"),
        ))
    }
}

async fn clear_session_network(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ClearNetworkResponse>, ApiError> {
    if state.sessions.clear_telemetry(&id).await {
        Ok(Json(ClearNetworkResponse { cleared: true, id }))
    } else {
        Err(ApiError::not_found(
            "session_not_found",
            format!("Session '{id}' was not found"),
        ))
    }
}

async fn get_session_network(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NetworkEventsResponse>, ApiError> {
    let Some((session_id, records, log_records)) = state.sessions.telemetry_for(Some(&id)).await
    else {
        return Err(ApiError::not_found(
            "session_not_found",
            format!("Session '{id}' was not found"),
        ));
    };
    let events: Vec<NetworkEventView> = records.into_iter().map(NetworkEventView::from).collect();
    let total_bytes = events.iter().map(|ev| ev.size).sum();
    let logs: Vec<LogEventView> = log_records.into_iter().map(LogEventView::from).collect();
    Ok(Json(NetworkEventsResponse {
        session_id: Some(session_id),
        events,
        total_bytes,
        logs,
    }))
}

#[derive(Debug, Deserialize)]
struct NetworkQuery {
    session_id: Option<String>,
}

async fn get_active_network(
    State(state): State<AppState>,
    Query(query): Query<NetworkQuery>,
) -> Json<NetworkEventsResponse> {
    match state
        .sessions
        .telemetry_for(query.session_id.as_deref())
        .await
    {
        Some((session_id, records, log_records)) => {
            let events: Vec<NetworkEventView> =
                records.into_iter().map(NetworkEventView::from).collect();
            let total_bytes = events.iter().map(|ev| ev.size).sum();
            let logs: Vec<LogEventView> = log_records.into_iter().map(LogEventView::from).collect();
            Json(NetworkEventsResponse {
                session_id: Some(session_id),
                events,
                total_bytes,
                logs,
            })
        }
        None => Json(NetworkEventsResponse {
            session_id: None,
            events: Vec::new(),
            total_bytes: 0,
            logs: Vec::new(),
        }),
    }
}

async fn extract_markdown(
    State(state): State<AppState>,
    Json(payload): Json<ExtractRequest>,
) -> Result<Json<ExtractResponse>, ApiError> {
    let html =
        resolve_extract_html(&state.sessions, &state.ad_hoc_browser_permits, &payload).await?;
    let html_bytes = html.len();
    let (markdown, extracted_tables) = extract_markdown_and_tables_async(html).await?;
    let tables = extracted_tables
        .into_iter()
        .map(|t| TableView {
            headers: t.headers,
            rows: t.rows,
        })
        .collect();
    let markdown_bytes = markdown.len();

    Ok(Json(ExtractResponse {
        markdown,
        tables,
        metadata: None,
        html_bytes,
        markdown_bytes,
    }))
}

async fn extract_tables(
    State(state): State<AppState>,
    Json(payload): Json<ExtractRequest>,
) -> Result<Json<ExtractResponse>, ApiError> {
    let html =
        resolve_extract_html(&state.sessions, &state.ad_hoc_browser_permits, &payload).await?;
    let html_bytes = html.len();
    let tables: Vec<TableView> = extract_tables_async(html)
        .await?
        .into_iter()
        .map(|t| TableView {
            headers: t.headers,
            rows: t.rows,
        })
        .collect();

    Ok(Json(ExtractResponse {
        markdown: format!("Extracted {} HTML table(s).", tables.len()),
        tables,
        metadata: None,
        html_bytes,
        markdown_bytes: 0,
    }))
}

async fn extract_metadata(
    State(state): State<AppState>,
    Json(payload): Json<ExtractRequest>,
) -> Result<Json<ExtractResponse>, ApiError> {
    let html =
        resolve_extract_html(&state.sessions, &state.ad_hoc_browser_permits, &payload).await?;
    let html_bytes = html.len();
    let (meta, markdown) = extract_metadata_async(html).await?;
    let markdown_bytes = markdown.len();

    Ok(Json(ExtractResponse {
        markdown,
        tables: Vec::new(),
        metadata: Some(MetadataView::from(meta)),
        html_bytes,
        markdown_bytes,
    }))
}

async fn resolve_or_launch_action_session(
    state: &AppState,
    payload: &ActionRunRequest,
    requested_url: Option<&url::Url>,
) -> Result<ManagedSession, ApiError> {
    if let Some(existing) =
        resolve_requested_session(&state.sessions, payload.session_id.as_deref()).await?
    {
        return Ok(existing);
    }

    let Some(url) = requested_url else {
        return Err(ApiError::bad_request(
            "missing_session_or_url",
            "No active browser session found; provide 'url' or 'session_id'",
        ));
    };

    let engine = EngineMode::parse(payload.engine.as_deref())?;
    let visibility = BrowserVisibility::from_headless_flag(payload.headless);
    let (browser, persona) = launch_browser_with_persona(
        visibility,
        engine,
        payload.persona.as_deref(),
        payload.proxy.as_deref(),
    )
    .await?;
    let page = match browser.default_page().await {
        Ok(page) => page,
        Err(err) => {
            close_browser_logged(&browser, "run_action default_page").await;
            return Err(ApiError::bad_gateway(
                "cdp_page_failed",
                "Failed to acquire default page",
                err,
            ));
        }
    };
    let telemetry = spawn_network_listener(&page).await;
    let summary = state
        .sessions
        .register_session(NewSessionRegistration {
            engine,
            persona: persona.key.to_owned(),
            visibility,
            browser,
            page,
            current_url: url.to_string(),
            title: String::new(),
            telemetry,
        })
        .await;
    state
        .sessions
        .resolve_session(Some(&summary.id))
        .await
        .ok_or_else(|| {
            ApiError::bad_gateway_msg(
                "session_registration_failed",
                "Failed to retrieve newly registered session",
            )
        })
}

async fn run_action(
    State(state): State<AppState>,
    Json(payload): Json<ActionRunRequest>,
) -> Result<Json<ActionRunResponse>, ApiError> {
    let started = Instant::now();

    let existing =
        resolve_requested_session(&state.sessions, payload.session_id.as_deref()).await?;

    let requested_url = match payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(raw) => Some(validate_public_http_url_resolved(raw).await?),
        None => None,
    };

    let session = match existing {
        Some(found) => found,
        None => resolve_or_launch_action_session(&state, &payload, requested_url.as_ref()).await?,
    };

    let navigated = if let Some(url) = requested_url {
        Some(
            navigate_session_and_sync(
                &state,
                &session,
                &url,
                &format!("Navigation to {url} failed"),
            )
            .await?,
        )
    } else {
        None
    };

    let mut message = format!(
        "Navigated via {} (persona: {})",
        session.engine, session.persona
    );
    let mut output = None;
    let mut ran_post_nav_action = false;

    if let Some(action) = payload
        .action
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        && action != "navigate"
    {
        let step_res = execute_page_action(
            &session.page,
            action,
            payload.selector.as_deref(),
            payload.value.as_deref(),
        )
        .await?;
        message = step_res.message;
        output = step_res.output;
        ran_post_nav_action = true;
    }

    let (final_url, title) = match navigated {
        Some(url_and_title) if !ran_post_nav_action => url_and_title,
        _ => {
            let final_url = session.page.url().await.unwrap_or_default();
            let title = session.page.title().await.unwrap_or_default();
            state
                .sessions
                .update_session_state(&session.id, final_url.clone(), title.clone())
                .await;
            (final_url, title)
        }
    };

    let network_events = session
        .network_events
        .read()
        .await
        .iter()
        .cloned()
        .map(NetworkEventView::from)
        .collect();

    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);

    Ok(Json(ActionRunResponse {
        success: true,
        session_id: session.id,
        url: final_url,
        title,
        status: StatusCode::OK.as_u16(),
        elapsed_ms,
        message,
        output,
        network_events,
    }))
}

async fn capture_screenshot(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<ScreenshotRequest>,
) -> Result<Json<ScreenshotResponse>, ApiError> {
    let requested_name = req.as_ref().and_then(|r| r.filename.as_deref());
    let (file_path, rel_path) = confine_screenshot_path(requested_name)?;

    let session_id = req.as_ref().and_then(|r| r.session_id.as_deref());
    let existing = resolve_requested_session(&state.sessions, session_id).await?;

    let target_url = match req
        .as_ref()
        .and_then(|r| r.url.as_deref())
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(raw) => Some(validate_public_http_url_resolved(raw).await?),
        None => None,
    };

    let (active_id, png_bytes) = if let Some(session) = existing {
        if let Some(url) = target_url {
            let _ = navigate_session_and_sync(
                &state,
                &session,
                &url,
                "Navigation failed before screenshot",
            )
            .await?;
        }
        let bytes = session.page.screenshot().await.map_err(|err| {
            ApiError::bad_gateway("screenshot_failed", "Screenshot capture failed", err)
        })?;
        (Some(session.id), bytes)
    } else if let Some(url) = target_url {
        let _permit = acquire_ad_hoc_browser_permit(&state.ad_hoc_browser_permits).await?;
        let (browser, _) =
            launch_browser_with_persona(BrowserVisibility::Headless, EngineMode::Cdp, None, None)
                .await?;
        let result = async {
            let page = browser.default_page().await.map_err(|err| {
                ApiError::bad_gateway("cdp_page_failed", "Failed to acquire page", err)
            })?;
            navigate_and_verify(&page, &url, "Navigation failed").await?;
            page.screenshot().await.map_err(|err| {
                ApiError::bad_gateway("screenshot_failed", "Screenshot capture failed", err)
            })
        }
        .await;
        close_browser_logged(&browser, "capture_screenshot").await;
        (None, result?)
    } else {
        return Err(ApiError::bad_request(
            "missing_session_or_url",
            "No active browser session found; launch a session or provide 'url'",
        ));
    };

    if let Some(parent) = file_path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|err| {
            ApiError::bad_gateway("io_error", "Failed to create screenshot directory", err)
        })?;
    }

    tokio::fs::write(&file_path, &png_bytes)
        .await
        .map_err(|err| ApiError::bad_gateway("io_error", "Failed to write screenshot file", err))?;

    let bytes_len = png_bytes.len();
    let image_base64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    let data_url = format!("data:image/png;base64,{image_base64}");

    Ok(Json(ScreenshotResponse {
        success: true,
        session_id: active_id,
        path: rel_path,
        bytes: bytes_len,
        image_base64,
        data_url,
    }))
}

async fn solve_captcha(
    State(state): State<AppState>,
    OptionalJson(req): OptionalJson<SolveCaptchaRequest>,
) -> Result<Json<SolveCaptchaResponse>, ApiError> {
    let session_id = req.as_ref().and_then(|r| r.session_id.as_deref());
    let existing = resolve_requested_session(&state.sessions, session_id).await?;

    let target_url = match req
        .as_ref()
        .and_then(|r| r.url.as_deref())
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(raw) => Some(validate_public_http_url_resolved(raw).await?),
        None => None,
    };

    let (active_id, solved_opt) = if let Some(session) = existing {
        if let Some(url) = target_url {
            let _ = navigate_session_and_sync(
                &state,
                &session,
                &url,
                "Navigation failed before CAPTCHA solve",
            )
            .await?;
        }
        let solved = session
            .page
            .solve_captcha_with(&SolveOptions::default())
            .await
            .map_err(|err| {
                ApiError::bad_gateway("captcha_solve_failed", "CAPTCHA solver failed", err)
            })?;
        (Some(session.id), solved)
    } else if let Some(url) = target_url {
        let _permit = acquire_ad_hoc_browser_permit(&state.ad_hoc_browser_permits).await?;
        let (browser, _) =
            launch_browser_with_persona(BrowserVisibility::Headless, EngineMode::Cdp, None, None)
                .await?;
        let res = async {
            let page = browser.default_page().await.map_err(|err| {
                ApiError::bad_gateway("cdp_page_failed", "Failed to acquire page", err)
            })?;
            navigate_and_verify(&page, &url, "Navigation failed").await?;
            page.solve_captcha_with(&SolveOptions::default())
                .await
                .map_err(|err| {
                    ApiError::bad_gateway("captcha_solve_failed", "CAPTCHA solver failed", err)
                })
        }
        .await;
        close_browser_logged(&browser, "solve_captcha").await;
        (None, res?)
    } else {
        return Err(ApiError::bad_request(
            "missing_session_or_url",
            "No active browser session found; launch a session or provide 'url'",
        ));
    };

    let resp = match solved_opt {
        Some(solved) => SolveCaptchaResponse {
            success: true,
            solved: true,
            session_id: active_id,
            captcha: Some(solved.captcha.to_string()),
            evidence: solved.evidence.map(|ev| ev.to_string()),
            attempts: solved.attempts,
            message: format!("{} — {}", solved.captcha, solved),
        },
        None => SolveCaptchaResponse {
            success: false,
            solved: false,
            session_id: active_id,
            captcha: None,
            evidence: None,
            attempts: 0,
            message: "No supported CAPTCHA challenge widget detected on the page.".to_owned(),
        },
    };

    Ok(Json(resp))
}

async fn start_crawler(
    State(state): State<AppState>,
    Json(payload): Json<CrawlerRequest>,
) -> Result<Json<CrawlerResponse>, ApiError> {
    let seed_url = validate_public_http_url_resolved(&payload.url).await?;
    let max_depth = payload.max_depth.unwrap_or(2);
    let max_pages = payload.max_pages.unwrap_or(MAX_CRAWL_PAGES);
    let origin_scope = OriginScope::from_flag(payload.same_origin);
    let sitemap_discovery = SitemapDiscovery::from_flag(payload.use_sitemap);

    let outcome = run_bfs_crawl(
        seed_url,
        max_depth,
        max_pages,
        origin_scope,
        sitemap_discovery,
        &state.ad_hoc_browser_permits,
    )
    .await?;
    let urls = outcome.pages.iter().map(|p| p.url.clone()).collect();
    Ok(Json(CrawlerResponse {
        pages_count: outcome.pages.len(),
        frontier_remaining: outcome.frontier_remaining,
        sitemap_urls_discovered: outcome.sitemap_urls_discovered,
        urls,
        pages: outcome.pages,
    }))
}
