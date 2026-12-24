//! Actix-Web HTTP route handlers backed by `sb_cdp`, `utilities::importer`, and `seleniumbase-rs-plugin-extractor`.

use std::time::Instant;

use actix_web::{HttpResponse, delete, get, http::StatusCode, post, web};
use base64::Engine as _;
use serde::Deserialize;

use seleniumbase_rs::sb_cdp::SolveOptions;
use seleniumbase_rs::tokio;
use seleniumbase_rs::utilities::importer::{
    ScriptImportOptions, import_playwright, import_puppeteer,
};
use seleniumbase_rs::utilities::python_importer::{ImportOptions, PythonSource, import_python};

use crate::crawler::{
    MAX_CRAWL_PAGES, MAX_MULTI_LOGIN_ACCOUNTS, OriginScope, SitemapDiscovery, run_bfs_crawl,
    run_multi_login_contexts,
};
use crate::error::ApiError;
use crate::extract::{
    format_metadata_markdown, markdown_from_html, metadata_from_html, resolve_extract_html,
    tables_from_html,
};
use crate::sessions::{
    BrowserVisibility, EngineMode, close_browser_logged, execute_page_action,
    launch_browser_with_persona, spawn_network_listener,
};
use crate::validation::{confine_screenshot_path, validate_public_http_url};
use crate::{
    ActionRunRequest, ActionRunResponse, AppState, ConvertRequest, ConvertResponse, CrawlerRequest,
    CrawlerResponse, CreateSessionRequest, DeleteSessionResponse, DiagnosticView, ExtractRequest,
    ExtractResponse, HealthResponse, LogEventView, MetadataView, MultiLoginRunRequest,
    MultiLoginRunResponse, NetworkEventView, NetworkEventsResponse, ScreenshotRequest,
    ScreenshotResponse, SessionListResponse, SessionSummary, SolveCaptchaRequest,
    SolveCaptchaResponse, TableView,
};

pub fn configure_api_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(health_check)
        .service(list_sessions)
        .service(create_session)
        .service(delete_session)
        .service(get_session_network)
        .service(get_active_network)
        .service(convert_code)
        .service(extract_markdown)
        .service(extract_tables)
        .service(extract_metadata)
        .service(run_action)
        .service(capture_screenshot)
        .service(solve_captcha)
        .service(start_crawler)
        .service(run_multi_login);
}

#[get("/api/health")]
async fn health_check(state: web::Data<AppState>) -> HttpResponse {
    let active_sessions = state.sessions.count().await;
    let active_session_id = state.sessions.active_id().await;
    HttpResponse::Ok().json(HealthResponse {
        status: "ok".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        engine: "sb_cdp".to_owned(),
        active_sessions,
        active_session_id,
    })
}

#[get("/api/sessions")]
async fn list_sessions(state: web::Data<AppState>) -> HttpResponse {
    let (active_session_id, items) = state.sessions.list_summaries().await;
    HttpResponse::Ok().json(SessionListResponse {
        active_session_id,
        sessions: items.into_iter().map(SessionSummary::from).collect(),
    })
}

#[post("/api/sessions")]
async fn create_session(
    state: web::Data<AppState>,
    payload: web::Json<CreateSessionRequest>,
) -> Result<HttpResponse, ApiError> {
    let engine = EngineMode::parse(payload.engine.as_deref())?;
    let target_url = match payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(raw) => Some(validate_public_http_url(raw)?),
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

    if let Some(url) = target_url
        && let Err(err) = page.goto(url.as_str()).await
    {
        close_browser_logged(&browser, "create_session goto").await;
        return Err(ApiError::bad_gateway(
            "navigation_failed",
            format!("Navigation failed for {url}"),
            err,
        ));
    }

    let current_url = page.url().await.unwrap_or_default();
    let title = page.title().await.unwrap_or_default();

    let summary = state
        .sessions
        .register_session(
            engine,
            persona.key.to_owned(),
            visibility,
            browser,
            page,
            current_url,
            title,
            telemetry,
        )
        .await;

    Ok(HttpResponse::Created().json(SessionSummary::from(summary)))
}

#[delete("/api/sessions/{id}")]
async fn delete_session(
    state: web::Data<AppState>,
    path: web::Path<String>,
) -> Result<HttpResponse, ApiError> {
    let id = path.into_inner();
    if state.sessions.close_session(&id).await? {
        Ok(HttpResponse::Ok().json(DeleteSessionResponse { closed: true, id }))
    } else {
        Err(ApiError::not_found(
            "session_not_found",
            format!("Session '{id}' was not found"),
        ))
    }
}

#[get("/api/sessions/{id}/network")]
async fn get_session_network(
    state: web::Data<AppState>,
    path: web::Path<String>,
) -> Result<HttpResponse, ApiError> {
    let id = path.into_inner();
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
    Ok(HttpResponse::Ok().json(NetworkEventsResponse {
        session_id: Some(session_id),
        events,
        total_bytes,
        logs,
    }))
}

#[derive(Deserialize)]
struct NetworkQuery {
    session_id: Option<String>,
}

#[get("/api/network/events")]
async fn get_active_network(
    state: web::Data<AppState>,
    query: web::Query<NetworkQuery>,
) -> HttpResponse {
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
            HttpResponse::Ok().json(NetworkEventsResponse {
                session_id: Some(session_id),
                events,
                total_bytes,
                logs,
            })
        }
        None => HttpResponse::Ok().json(NetworkEventsResponse {
            session_id: None,
            events: Vec::new(),
            total_bytes: 0,
            logs: Vec::new(),
        }),
    }
}

#[post("/api/importer/convert")]
async fn convert_code(payload: web::Json<ConvertRequest>) -> Result<HttpResponse, ApiError> {
    if payload.source.trim().is_empty() {
        return Err(ApiError::bad_request(
            "empty_source",
            "Source script must not be empty",
        ));
    }

    let lang = payload.language.as_deref().unwrap_or("python");
    match lang {
        "playwright" | "playwright-js" | "playwright-ts" => {
            let result = import_playwright(&payload.source, &ScriptImportOptions::default())
                .map_err(|err| {
                    ApiError::bad_request_with_source(
                        "import_failed",
                        "Playwright import failed",
                        err,
                    )
                })?;
            let is_complete = result.is_complete();
            let diagnostics = result
                .diagnostics
                .into_iter()
                .map(|d| DiagnosticView {
                    line: d.line,
                    severity: format!("{:?}", d.severity),
                    message: d.message,
                })
                .collect();
            Ok(HttpResponse::Ok().json(ConvertResponse {
                rust: result.rust,
                diagnostics,
                is_complete,
            }))
        }
        "puppeteer" | "recorder-json" => {
            let result = import_puppeteer(&payload.source, &ScriptImportOptions::default())
                .map_err(|err| {
                    ApiError::bad_request_with_source(
                        "import_failed",
                        "Puppeteer import failed",
                        err,
                    )
                })?;
            let is_complete = result.is_complete();
            let diagnostics = result
                .diagnostics
                .into_iter()
                .map(|d| DiagnosticView {
                    line: d.line,
                    severity: format!("{:?}", d.severity),
                    message: d.message,
                })
                .collect();
            Ok(HttpResponse::Ok().json(ConvertResponse {
                rust: result.rust,
                diagnostics,
                is_complete,
            }))
        }
        _ => {
            let options = ImportOptions {
                source: PythonSource::Auto,
                test_name: payload.test_name.clone(),
            };
            let result = import_python(&payload.source, &options);
            let is_complete = !result.diagnostics.iter().any(|d| {
                d.severity == seleniumbase_rs::utilities::python_importer::ImportSeverity::Error
            });

            Ok(HttpResponse::Ok().json(ConvertResponse {
                rust: result.rust,
                diagnostics: result
                    .diagnostics
                    .into_iter()
                    .map(|d| DiagnosticView {
                        line: d.line,
                        severity: format!("{:?}", d.severity),
                        message: d.message,
                    })
                    .collect(),
                is_complete,
            }))
        }
    }
}

#[post("/api/extract/markdown")]
async fn extract_markdown(
    state: web::Data<AppState>,
    payload: web::Json<ExtractRequest>,
) -> Result<HttpResponse, ApiError> {
    let html = resolve_extract_html(&state.sessions, &payload).await?;
    let markdown = markdown_from_html(&html);
    let tables = tables_from_html(&html)
        .into_iter()
        .map(|t| TableView {
            headers: t.headers,
            rows: t.rows,
        })
        .collect();
    let html_bytes = html.len();
    let markdown_bytes = markdown.len();

    Ok(HttpResponse::Ok().json(ExtractResponse {
        markdown,
        tables,
        metadata: None,
        html_bytes,
        markdown_bytes,
    }))
}

#[post("/api/extract/tables")]
async fn extract_tables(
    state: web::Data<AppState>,
    payload: web::Json<ExtractRequest>,
) -> Result<HttpResponse, ApiError> {
    let html = resolve_extract_html(&state.sessions, &payload).await?;
    let tables: Vec<TableView> = tables_from_html(&html)
        .into_iter()
        .map(|t| TableView {
            headers: t.headers,
            rows: t.rows,
        })
        .collect();
    let html_bytes = html.len();

    Ok(HttpResponse::Ok().json(ExtractResponse {
        markdown: format!("Extracted {} HTML table(s).", tables.len()),
        tables,
        metadata: None,
        html_bytes,
        markdown_bytes: 0,
    }))
}

#[post("/api/extract/metadata")]
async fn extract_metadata(
    state: web::Data<AppState>,
    payload: web::Json<ExtractRequest>,
) -> Result<HttpResponse, ApiError> {
    let html = resolve_extract_html(&state.sessions, &payload).await?;
    let meta = metadata_from_html(&html);
    let markdown = format_metadata_markdown(&meta);
    let html_bytes = html.len();
    let markdown_bytes = markdown.len();

    Ok(HttpResponse::Ok().json(ExtractResponse {
        markdown,
        tables: Vec::new(),
        metadata: Some(MetadataView::from(meta)),
        html_bytes,
        markdown_bytes,
    }))
}

#[post("/api/actions/run")]
async fn run_action(
    state: web::Data<AppState>,
    payload: web::Json<ActionRunRequest>,
) -> Result<HttpResponse, ApiError> {
    let started = Instant::now();

    let requested_url = match payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(raw) => Some(validate_public_http_url(raw)?),
        None => None,
    };

    let existing = state
        .sessions
        .resolve_session(payload.session_id.as_deref())
        .await;

    let session = if let Some(existing) = existing {
        existing
    } else if let Some(ref url) = requested_url {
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
            .register_session(
                engine,
                persona.key.to_owned(),
                visibility,
                browser,
                page,
                url.to_string(),
                String::new(),
                telemetry,
            )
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
            })?
    } else {
        return Err(ApiError::bad_request(
            "missing_session_or_url",
            "No active browser session found; provide 'url' or 'session_id'",
        ));
    };

    if let Some(url) = requested_url {
        session.page.goto(url.as_str()).await.map_err(|err| {
            ApiError::bad_gateway(
                "navigation_failed",
                format!("Navigation to {url} failed"),
                err,
            )
        })?;
    }

    let mut message = format!(
        "Navigated via {} (persona: {})",
        session.engine, session.persona
    );
    let mut output = None;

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
    }

    let final_url = session.page.url().await.unwrap_or_default();
    let title = session.page.title().await.unwrap_or_default();
    state
        .sessions
        .update_session_state(&session.id, final_url.clone(), title.clone())
        .await;

    let network_events = session
        .network_events
        .read()
        .await
        .iter()
        .cloned()
        .map(NetworkEventView::from)
        .collect();

    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(0);

    Ok(HttpResponse::Ok().json(ActionRunResponse {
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

#[post("/api/actions/screenshot")]
async fn capture_screenshot(
    state: web::Data<AppState>,
    payload: Option<web::Json<ScreenshotRequest>>,
) -> Result<HttpResponse, ApiError> {
    let req = payload.map(web::Json::into_inner);
    let requested_name = req.as_ref().and_then(|r| r.filename.as_deref());
    let (file_path, rel_path) = confine_screenshot_path(requested_name)?;

    let target_url = match req
        .as_ref()
        .and_then(|r| r.url.as_deref())
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(raw) => Some(validate_public_http_url(raw)?),
        None => None,
    };

    let session_id = req.as_ref().and_then(|r| r.session_id.as_deref());
    let existing = state.sessions.resolve_session(session_id).await;

    let (active_id, png_bytes) = if let Some(session) = existing {
        if let Some(url) = target_url {
            session.page.goto(url.as_str()).await.map_err(|err| {
                ApiError::bad_gateway(
                    "navigation_failed",
                    "Navigation failed before screenshot",
                    err,
                )
            })?;
        }
        let bytes = session.page.screenshot().await.map_err(|err| {
            ApiError::bad_gateway("screenshot_failed", "Screenshot capture failed", err)
        })?;
        (Some(session.id), bytes)
    } else if let Some(url) = target_url {
        let (browser, _) =
            launch_browser_with_persona(BrowserVisibility::Headless, EngineMode::Cdp, None, None)
                .await?;
        let result = async {
            let page = browser.default_page().await.map_err(|err| {
                ApiError::bad_gateway("cdp_page_failed", "Failed to acquire page", err)
            })?;
            page.goto(url.as_str()).await.map_err(|err| {
                ApiError::bad_gateway("navigation_failed", "Navigation failed", err)
            })?;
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

    Ok(HttpResponse::Ok().json(ScreenshotResponse {
        success: true,
        session_id: active_id,
        path: rel_path,
        bytes: bytes_len,
        image_base64,
        data_url,
    }))
}

#[post("/api/actions/solve-captcha")]
async fn solve_captcha(
    state: web::Data<AppState>,
    payload: Option<web::Json<SolveCaptchaRequest>>,
) -> Result<HttpResponse, ApiError> {
    let req = payload.map(web::Json::into_inner);
    let target_url = match req
        .as_ref()
        .and_then(|r| r.url.as_deref())
        .map(str::trim)
        .filter(|u| !u.is_empty())
    {
        Some(raw) => Some(validate_public_http_url(raw)?),
        None => None,
    };

    let session_id = req.as_ref().and_then(|r| r.session_id.as_deref());
    let existing = state.sessions.resolve_session(session_id).await;

    let (active_id, solved_opt) = if let Some(session) = existing {
        if let Some(url) = target_url {
            session.page.goto(url.as_str()).await.map_err(|err| {
                ApiError::bad_gateway(
                    "navigation_failed",
                    "Navigation failed before CAPTCHA solve",
                    err,
                )
            })?;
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
        let (browser, _) =
            launch_browser_with_persona(BrowserVisibility::Headless, EngineMode::Cdp, None, None)
                .await?;
        let res = async {
            let page = browser.default_page().await.map_err(|err| {
                ApiError::bad_gateway("cdp_page_failed", "Failed to acquire page", err)
            })?;
            page.goto(url.as_str()).await.map_err(|err| {
                ApiError::bad_gateway("navigation_failed", "Navigation failed", err)
            })?;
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

    Ok(HttpResponse::Ok().json(resp))
}

#[post("/api/crawler/start")]
async fn start_crawler(payload: web::Json<CrawlerRequest>) -> Result<HttpResponse, ApiError> {
    let seed_url = validate_public_http_url(&payload.url)?;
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
    )
    .await?;
    let urls = outcome.pages.iter().map(|p| p.url.clone()).collect();
    Ok(HttpResponse::Ok().json(CrawlerResponse {
        pages_count: outcome.pages.len(),
        frontier_remaining: outcome.frontier_remaining,
        sitemap_urls_discovered: outcome.sitemap_urls_discovered,
        urls,
        pages: outcome.pages,
    }))
}

#[post("/api/multi-login/run")]
async fn run_multi_login(
    payload: web::Json<MultiLoginRunRequest>,
) -> Result<HttpResponse, ApiError> {
    let target_url = validate_public_http_url(&payload.url)?;
    let engine = EngineMode::parse(payload.engine.as_deref())?;

    if payload.accounts.is_empty() {
        return Err(ApiError::bad_request(
            "empty_accounts",
            "Provide at least one account to run isolated multi-login",
        ));
    }

    if payload.accounts.len() > MAX_MULTI_LOGIN_ACCOUNTS {
        return Err(ApiError::bad_request(
            "too_many_accounts",
            format!("Maximum {MAX_MULTI_LOGIN_ACCOUNTS} accounts supported per run"),
        ));
    }

    tracing::info!(
        "Starting concurrent isolated multi-login ({}) for {} account(s) on {}",
        engine.as_str(),
        payload.accounts.len(),
        target_url
    );

    let sessions = run_multi_login_contexts(target_url, engine, payload.accounts.clone()).await?;
    let successful_logins = sessions.iter().filter(|s| s.authenticated).count();

    Ok(HttpResponse::Ok().json(MultiLoginRunResponse {
        total_accounts: payload.accounts.len(),
        successful_logins,
        sessions,
    }))
}
