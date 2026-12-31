//! SeleniumBase-RS Web Studio Backend
//! Axum HTTP server providing live `sb_cdp` session management, visual automation studio,
//! HTML extraction, script-to-Rust conversion, and web crawling.

mod actions;
mod crawler;
mod error;
mod extract;
mod handlers;
mod importer;
mod sessions;
mod validation;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use seleniumbase_rs::tokio;
use seleniumbase_rs::tokio::net::TcpListener;
use seleniumbase_rs::tokio::sync::Semaphore;
use seleniumbase_rs_plugin_extractor::html::PageMetadata;
use serde::{Deserialize, Serialize};
use specta::Type;
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;
use tracing::{info, warn};
use tracing_subscriber::{EnvFilter, FmtSubscriber};

use crate::handlers::api_router;
use crate::sessions::{LogEventRecord, NetworkEventRecord, SessionInfoView, SessionManager};
use crate::validation::resolve_bind_addr;

const MAX_REQUEST_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_MAX_AD_HOC_BROWSERS: usize = 4;

#[derive(Clone, Debug)]
pub struct AppState {
    pub sessions: SessionManager,
    pub ad_hoc_browser_permits: Arc<Semaphore>,
}

impl AppState {
    pub fn new(sessions: SessionManager, max_ad_hoc_browsers: usize) -> Self {
        Self {
            sessions,
            ad_hoc_browser_permits: Arc::new(Semaphore::new(max_ad_hoc_browsers.max(1))),
        }
    }
}

fn resolve_max_ad_hoc_browsers() -> usize {
    let raw = std::env::var("SB_WEB_MAX_AD_HOC_BROWSERS").ok();
    resolve_max_ad_hoc_browsers_from(raw.as_deref())
}

fn resolve_max_ad_hoc_browsers_from(raw: Option<&str>) -> usize {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|&count| count > 0)
        .unwrap_or(DEFAULT_MAX_AD_HOC_BROWSERS)
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct ApiErrorResponse {
    pub error: String,
    pub code: String,
    pub status: u16,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub engine: String,
    pub active_sessions: usize,
    #[serde(default)]
    pub active_session_id: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, Type)]
pub struct CreateSessionRequest {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub persona: Option<String>,
    #[serde(default)]
    pub headless: Option<bool>,
    #[serde(default)]
    pub proxy: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct SessionSummary {
    pub id: String,
    pub engine: String,
    pub persona: String,
    pub headless: bool,
    pub current_url: String,
    pub title: String,
    pub created_at_epoch_ms: u64,
    pub network_events_count: usize,
    pub is_active: bool,
}

impl From<SessionInfoView> for SessionSummary {
    fn from(info: SessionInfoView) -> Self {
        Self {
            id: info.id,
            engine: info.engine,
            persona: info.persona,
            headless: info.headless,
            current_url: info.current_url,
            title: info.title,
            created_at_epoch_ms: info.created_at_epoch_ms,
            network_events_count: info.network_events_count,
            is_active: info.is_active,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct SessionListResponse {
    #[serde(default)]
    pub active_session_id: Option<String>,
    pub sessions: Vec<SessionSummary>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct DeleteSessionResponse {
    pub closed: bool,
    pub id: String,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct FocusSessionResponse {
    pub focused: bool,
    pub id: String,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct ClearNetworkResponse {
    pub cleared: bool,
    pub id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct NetworkEventView {
    pub method: String,
    pub status: u16,
    pub url: String,
    pub resource_type: String,
    pub time_ms: u64,
    pub size: u64,
}

impl From<NetworkEventRecord> for NetworkEventView {
    fn from(record: NetworkEventRecord) -> Self {
        Self {
            method: record.method,
            status: record.status,
            url: record.url,
            resource_type: record.resource_type,
            time_ms: record.time_ms,
            size: record.size,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct LogEventView {
    pub level: String,
    pub source: String,
    pub text: String,
    pub url: String,
    pub timestamp_ms: u64,
}

impl From<LogEventRecord> for LogEventView {
    fn from(record: LogEventRecord) -> Self {
        Self {
            level: record.level,
            source: record.source,
            text: record.text,
            url: record.url,
            timestamp_ms: record.timestamp_ms,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct NetworkEventsResponse {
    #[serde(default)]
    pub session_id: Option<String>,
    pub events: Vec<NetworkEventView>,
    pub total_bytes: u64,
    #[serde(default)]
    pub logs: Vec<LogEventView>,
}

#[derive(Debug, Deserialize, Serialize, Type)]
pub struct ConvertRequest {
    pub source: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default = "default_test_name")]
    pub test_name: String,
}

fn default_test_name() -> String {
    "web_converted_test".to_owned()
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct ConvertResponse {
    pub rust: String,
    pub diagnostics: Vec<DiagnosticView>,
    pub is_complete: bool,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct DiagnosticView {
    pub line: usize,
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Deserialize, Serialize, Type)]
pub struct ExtractRequest {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct MetadataView {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub keywords: Vec<String>,
    #[serde(default)]
    pub canonical_url: Option<String>,
    #[serde(default)]
    pub favicon: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub charset: Option<String>,
    #[serde(default)]
    pub og_title: Option<String>,
    #[serde(default)]
    pub og_description: Option<String>,
    #[serde(default)]
    pub og_image: Option<String>,
    #[serde(default)]
    pub og_url: Option<String>,
    #[serde(default)]
    pub og_type: Option<String>,
    #[serde(default)]
    pub og_site_name: Option<String>,
    #[serde(default)]
    pub twitter_card: Option<String>,
    #[serde(default)]
    pub twitter_title: Option<String>,
    #[serde(default)]
    pub twitter_description: Option<String>,
    #[serde(default)]
    pub twitter_image: Option<String>,
}

impl From<PageMetadata> for MetadataView {
    fn from(meta: PageMetadata) -> Self {
        Self {
            title: meta.title,
            description: meta.description,
            keywords: meta.keywords,
            canonical_url: meta.canonical_url,
            favicon: meta.favicon,
            author: meta.author,
            language: meta.language,
            charset: meta.charset,
            og_title: meta.og_title,
            og_description: meta.og_description,
            og_image: meta.og_image,
            og_url: meta.og_url,
            og_type: meta.og_type,
            og_site_name: meta.og_site_name,
            twitter_card: meta.twitter_card,
            twitter_title: meta.twitter_title,
            twitter_description: meta.twitter_description,
            twitter_image: meta.twitter_image,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct ExtractResponse {
    pub markdown: String,
    pub tables: Vec<TableView>,
    #[serde(default)]
    pub metadata: Option<MetadataView>,
    pub html_bytes: usize,
    pub markdown_bytes: usize,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct TableView {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize, Type)]
pub struct ActionRunRequest {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub persona: Option<String>,
    #[serde(default)]
    pub headless: Option<bool>,
    #[serde(default)]
    pub proxy: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub selector: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct ActionRunResponse {
    pub success: bool,
    pub session_id: String,
    pub url: String,
    pub title: String,
    pub status: u16,
    pub elapsed_ms: u64,
    pub message: String,
    #[serde(default)]
    pub output: Option<String>,
    pub network_events: Vec<NetworkEventView>,
}

#[derive(Debug, Deserialize, Serialize, Type)]
pub struct ScreenshotRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct ScreenshotResponse {
    pub success: bool,
    #[serde(default)]
    pub session_id: Option<String>,
    pub path: String,
    pub bytes: usize,
    pub image_base64: String,
    pub data_url: String,
}

#[derive(Debug, Deserialize, Serialize, Type)]
pub struct SolveCaptchaRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct SolveCaptchaResponse {
    pub success: bool,
    pub solved: bool,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub captcha: Option<String>,
    #[serde(default)]
    pub evidence: Option<String>,
    pub attempts: u32,
    pub message: String,
}

#[derive(Debug, Deserialize, Serialize, Type)]
pub struct CrawlerRequest {
    pub url: String,
    #[serde(default)]
    pub max_depth: Option<usize>,
    #[serde(default)]
    pub max_pages: Option<usize>,
    #[serde(default)]
    pub same_origin: Option<bool>,
    #[serde(default)]
    pub use_sitemap: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct CrawledPage {
    pub url: String,
    pub depth: usize,
    pub title: String,
    pub links_count: usize,
    pub status: u16,
}

#[derive(Debug, Serialize, Deserialize, Type)]
pub struct CrawlerResponse {
    pub pages_count: usize,
    pub frontier_remaining: usize,
    pub sitemap_urls_discovered: usize,
    pub urls: Vec<String>,
    pub pages: Vec<CrawledPage>,
}

fn build_app(state: AppState) -> Router {
    api_router()
        .fallback_service(ServeDir::new("./public").append_index_html_on_directories(true))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .layer(CompressionLayer::new())
        .layer(CorsLayer::permissive())
        .with_state(state)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            warn!("Failed to listen for Ctrl+C shutdown signal: {err}");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                if stream.recv().await.is_none() {
                    warn!("SIGTERM signal stream closed unexpectedly");
                    std::future::pending::<()>().await;
                }
            }
            Err(err) => {
                warn!("Failed to install SIGTERM handler: {err}");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {
            info!("Received Ctrl+C; shutting down Web Studio...");
        }
        () = terminate => {
            info!("Received SIGTERM; shutting down Web Studio...");
        }
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let subscriber = FmtSubscriber::builder().with_env_filter(filter).finish();
    let _ = tracing::subscriber::set_global_default(subscriber);

    let (host, port) = resolve_bind_addr()?;
    let sessions = SessionManager::new();
    let max_ad_hoc_browsers = resolve_max_ad_hoc_browsers();
    let app = build_app(AppState::new(sessions.clone(), max_ad_hoc_browsers));

    let listener = TcpListener::bind((host.as_str(), port)).await?;
    info!("SeleniumBase-RS Web Studio running at http://{host}:{port}");

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;

    let closed = sessions.close_all().await;
    if closed > 0 {
        info!("Closed {closed} active browser session(s) during shutdown");
    }

    serve_result
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode, header};
    use http_body_util::BodyExt as _;
    use serde::de::DeserializeOwned;
    use tower::ServiceExt as _;

    use super::*;
    use crate::extract::{markdown_from_html, metadata_from_html, tables_from_html};
    use crate::validation::{
        LocalAccessPolicy, confine_screenshot_path, resolve_bind_addr_from,
        validate_http_url_with_policy,
    };

    fn test_app() -> Router {
        build_app(AppState::new(
            SessionManager::new(),
            DEFAULT_MAX_AD_HOC_BROWSERS,
        ))
    }

    async fn send_request(
        app: &Router,
        method: Method,
        uri: &str,
        raw_body: Option<(&str, &str)>,
    ) -> (StatusCode, Vec<u8>) {
        let mut builder = Request::builder().method(method).uri(uri);
        let body = match raw_body {
            Some((content_type, content)) => {
                builder = builder.header(header::CONTENT_TYPE, content_type);
                Body::from(content.to_owned())
            }
            None => Body::empty(),
        };
        let req = builder.body(body).expect("build test request");
        let response = app
            .clone()
            .oneshot(req)
            .await
            .expect("infallible router response");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("collect response body")
            .to_bytes()
            .to_vec();
        (status, bytes)
    }

    async fn get_json<T: DeserializeOwned>(app: &Router, uri: &str) -> (StatusCode, T) {
        let (status, bytes) = send_request(app, Method::GET, uri, None).await;
        let parsed = serde_json::from_slice(&bytes).expect("parse JSON response");
        (status, parsed)
    }

    async fn post_json<B: Serialize, T: DeserializeOwned>(
        app: &Router,
        uri: &str,
        payload: &B,
    ) -> (StatusCode, T) {
        let raw = serde_json::to_string(payload).expect("serialize test payload");
        let (status, bytes) =
            send_request(app, Method::POST, uri, Some(("application/json", &raw))).await;
        let parsed = serde_json::from_slice(&bytes).expect("parse JSON response");
        (status, parsed)
    }

    #[test]
    fn bind_addr_uses_defaults_and_validates_port() {
        let (host, port) = resolve_bind_addr_from(None, None).expect("default bind");
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 8080);

        let (host, port) =
            resolve_bind_addr_from(Some("0.0.0.0"), Some("9090")).expect("custom bind");
        assert_eq!(host, "0.0.0.0");
        assert_eq!(port, 9090);

        assert!(resolve_bind_addr_from(None, Some("0")).is_err());
        assert!(resolve_bind_addr_from(None, Some("not-a-port")).is_err());
    }

    #[test]
    fn url_validation_blocks_ssrf_and_non_http_schemes() {
        assert!(
            validate_http_url_with_policy(
                "https://example.com/path?a=1",
                LocalAccessPolicy::RestrictPrivate,
            )
            .is_ok()
        );
        assert!(
            validate_http_url_with_policy(
                "http://example.com:8080",
                LocalAccessPolicy::RestrictPrivate,
            )
            .is_ok()
        );
        assert!(
            validate_http_url_with_policy(
                "https://localhost.example.com/",
                LocalAccessPolicy::RestrictPrivate,
            )
            .is_ok()
        );

        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<h1>x</h1>",
            "ftp://example.com/resource",
            "http://127.0.0.1:8080",
            "http://localhost/admin",
            "http://localhost./admin",
            "http://app.localhost/admin",
            "http://printer.local/",
            "http://metadata.google.internal/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
            "http://10.0.0.5/",
            "http://192.168.1.1/",
            "http://192.0.2.1/",
            "http://224.0.0.1/",
            "http://255.255.255.255/",
            "http://[::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:10.0.0.1]/",
            "http://[fe80::1]/",
            "http://[ff02::1]/",
        ] {
            assert!(
                validate_http_url_with_policy(bad, LocalAccessPolicy::RestrictPrivate).is_err(),
                "expected URL '{bad}' to be rejected"
            );
        }
    }

    #[test]
    fn screenshot_filename_is_confined_to_latest_logs() {
        let (path, rel) = confine_screenshot_path(None).expect("default screenshot");
        assert_eq!(rel, "latest_logs/latest_screenshot.png");
        assert!(path.ends_with("latest_screenshot.png"));

        let (_, rel_custom) = confine_screenshot_path(Some("capture_1")).expect("custom name");
        assert_eq!(rel_custom, "latest_logs/capture_1.png");

        assert!(confine_screenshot_path(Some("../escape.png")).is_err());
        assert!(confine_screenshot_path(Some("sub/dir.png")).is_err());
        assert!(confine_screenshot_path(Some(".hidden.png")).is_err());
    }

    #[test]
    fn html_to_markdown_and_tables_parse_real_markup() {
        let html = r#"
            <html>
              <head><title>Extractor Check</title><meta name="description" content="Real parser"></head>
              <body>
                <nav>ignored nav</nav>
                <h1>Automation Report</h1>
                <p>Built on <strong>Pure CDP</strong>.</p>
                <table>
                  <thead><tr><th>Service</th><th>Status</th></tr></thead>
                  <tbody>
                    <tr><td>CDP</td><td>Online</td></tr>
                    <tr><td>Extractor</td><td>Ready</td></tr>
                  </tbody>
                </table>
              </body>
            </html>
        "#;

        let md = markdown_from_html(html);
        assert!(md.contains("# Automation Report"));
        assert!(md.contains("**Pure CDP**"));
        assert!(!md.contains("ignored nav"));

        let tables = tables_from_html(html);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].headers, vec!["Service", "Status"]);
        assert_eq!(
            tables[0].rows,
            vec![vec!["CDP", "Online"], vec!["Extractor", "Ready"]]
        );

        let meta = metadata_from_html(html);
        assert_eq!(meta.title.as_deref(), Some("Extractor Check"));
        assert_eq!(meta.description.as_deref(), Some("Real parser"));
    }

    #[tokio::test]
    async fn health_and_session_lifecycle_endpoints_work_offline() {
        let app = test_app();

        let (health_status, health_res): (_, HealthResponse) = get_json(&app, "/api/health").await;
        assert_eq!(health_status, StatusCode::OK);
        assert_eq!(health_res.status, "ok");
        assert_eq!(health_res.engine, "sb_cdp");
        assert_eq!(health_res.active_sessions, 0);

        let (list_status, list_res): (_, SessionListResponse) =
            get_json(&app, "/api/sessions").await;
        assert_eq!(list_status, StatusCode::OK);
        assert!(list_res.sessions.is_empty());
        assert!(list_res.active_session_id.is_none());

        let (del_status, del_bytes) =
            send_request(&app, Method::DELETE, "/api/sessions/sess-9999", None).await;
        assert_eq!(del_status, StatusCode::NOT_FOUND);
        let del_err: ApiErrorResponse =
            serde_json::from_slice(&del_bytes).expect("parse delete error body");
        assert_eq!(del_err.code, "session_not_found");
        assert_eq!(del_err.status, StatusCode::NOT_FOUND.as_u16());

        let (sess_net_status, sess_net_err): (_, ApiErrorResponse) =
            get_json(&app, "/api/sessions/sess-9999/network").await;
        assert_eq!(sess_net_status, StatusCode::NOT_FOUND);
        assert_eq!(sess_net_err.code, "session_not_found");

        let (focus_status, focus_bytes) =
            send_request(&app, Method::POST, "/api/sessions/sess-9999/focus", None).await;
        assert_eq!(focus_status, StatusCode::NOT_FOUND);
        let focus_err: ApiErrorResponse =
            serde_json::from_slice(&focus_bytes).expect("parse focus error body");
        assert_eq!(focus_err.code, "session_not_found");

        let (clear_status, clear_bytes) = send_request(
            &app,
            Method::DELETE,
            "/api/sessions/sess-9999/network",
            None,
        )
        .await;
        assert_eq!(clear_status, StatusCode::NOT_FOUND);
        let clear_err: ApiErrorResponse =
            serde_json::from_slice(&clear_bytes).expect("parse clear network error body");
        assert_eq!(clear_err.code, "session_not_found");

        let (net_status, net_res): (_, NetworkEventsResponse) =
            get_json(&app, "/api/network/events").await;
        assert_eq!(net_status, StatusCode::OK);
        assert!(net_res.events.is_empty());
        assert_eq!(net_res.total_bytes, 0);
    }

    #[tokio::test]
    async fn extract_endpoints_process_html_payloads_offline() {
        let app = test_app();

        let (md_status, md_res): (_, ExtractResponse) = post_json(
            &app,
            "/api/extract/markdown",
            &ExtractRequest {
                url: None,
                html: Some("<h1>Hello</h1><p>World</p>".to_owned()),
                session_id: None,
            },
        )
        .await;
        assert_eq!(md_status, StatusCode::OK);
        assert!(md_res.markdown.contains("# Hello"));
        assert!(md_res.markdown.contains("World"));

        let (table_status, table_res): (_, ExtractResponse) = post_json(
            &app,
            "/api/extract/tables",
            &ExtractRequest {
                url: None,
                html: Some("<table><tr><th>Col</th></tr><tr><td>Val</td></tr></table>".to_owned()),
                session_id: None,
            },
        )
        .await;
        assert_eq!(table_status, StatusCode::OK);
        assert_eq!(table_res.tables.len(), 1);
        assert_eq!(table_res.tables[0].headers, vec!["Col"]);
        assert_eq!(table_res.tables[0].rows, vec![vec!["Val"]]);

        let (meta_status, meta_res): (_, ExtractResponse) = post_json(
            &app,
            "/api/extract/metadata",
            &ExtractRequest {
                url: None,
                html: Some("<html><head><title>Meta Demo</title></head></html>".to_owned()),
                session_id: None,
            },
        )
        .await;
        assert_eq!(meta_status, StatusCode::OK);
        assert_eq!(
            meta_res.metadata.and_then(|m| m.title).as_deref(),
            Some("Meta Demo")
        );
    }

    #[tokio::test]
    async fn importer_and_action_validation_endpoints_work_offline() {
        let app = test_app();

        let (convert_status, convert_res): (_, ConvertResponse) = post_json(
            &app,
            "/api/importer/convert",
            &ConvertRequest {
                source: "from seleniumbase import BaseCase\nclass T(BaseCase):\n    def test_a(self):\n        self.open('https://example.com')".to_owned(),
                language: Some("python".to_owned()),
                test_name: "converted_offline".to_owned(),
            },
        )
        .await;
        assert_eq!(convert_status, StatusCode::OK);
        assert!(convert_res.rust.contains("example.com"));

        let (pw_status, pw_res): (_, ConvertResponse) = post_json(
            &app,
            "/api/importer/convert",
            &ConvertRequest {
                source: "const page: Page = await browser.newPage();\nawait page.goto('https://example.com');".to_owned(),
                language: Some("playwright-ts".to_owned()),
                test_name: "custom_pw_flow".to_owned(),
            },
        )
        .await;
        assert_eq!(pw_status, StatusCode::OK);
        assert!(pw_res.rust.contains("custom_pw_flow"));

        let (rec_status, rec_res): (_, ConvertResponse) = post_json(
            &app,
            "/api/importer/convert",
            &ConvertRequest {
                source:
                    r#"{"title":"Demo","steps":[{"type":"navigate","url":"https://example.com"}]}"#
                        .to_owned(),
                language: Some("recorder-json".to_owned()),
                test_name: "recorded_checkout_flow".to_owned(),
            },
        )
        .await;
        assert_eq!(rec_status, StatusCode::OK);
        assert!(rec_res.rust.contains("example.com"));

        let (bad_status, bad_err): (_, ApiErrorResponse) = post_json(
            &app,
            "/api/actions/run",
            &ActionRunRequest {
                url: Some("file:///etc/passwd".to_owned()),
                session_id: None,
                engine: None,
                persona: None,
                headless: None,
                proxy: None,
                action: None,
                selector: None,
                value: None,
            },
        )
        .await;
        assert_eq!(bad_status, StatusCode::BAD_REQUEST);
        assert_eq!(bad_err.code, "invalid_url");
    }

    #[tokio::test]
    async fn optional_json_endpoints_handle_empty_and_invalid_bodies_offline() {
        let app = test_app();

        let (empty_status, empty_bytes) =
            send_request(&app, Method::POST, "/api/actions/screenshot", None).await;
        assert_eq!(empty_status, StatusCode::BAD_REQUEST);
        let empty_err: ApiErrorResponse =
            serde_json::from_slice(&empty_bytes).expect("parse empty screenshot error");
        assert_eq!(empty_err.code, "missing_session_or_url");

        let (bad_json_status, bad_json_bytes) = send_request(
            &app,
            Method::POST,
            "/api/actions/solve-captcha",
            Some(("application/json", "{not-json")),
        )
        .await;
        assert_eq!(bad_json_status, StatusCode::BAD_REQUEST);
        let bad_json_err: ApiErrorResponse =
            serde_json::from_slice(&bad_json_bytes).expect("parse invalid json error");
        assert_eq!(bad_json_err.code, "invalid_json");
    }

    #[test]
    fn engine_mode_parses_and_distinguishes_uc_from_cdp() {
        use std::path::Path;

        use crate::sessions::{BrowserVisibility, EngineMode, build_launch_options};

        assert_eq!(EngineMode::parse(None).expect("default"), EngineMode::Uc);
        assert_eq!(
            EngineMode::parse(Some("cdp")).expect("cdp"),
            EngineMode::Cdp
        );
        assert!(EngineMode::parse(Some("webdriver")).is_err());

        let (uc_opts, _) = build_launch_options(
            BrowserVisibility::Headless,
            EngineMode::Uc,
            Some("macos"),
            None,
        )
        .expect("uc opts");
        let (cdp_opts, _) = build_launch_options(
            BrowserVisibility::Headless,
            EngineMode::Cdp,
            Some("macos"),
            None,
        )
        .expect("cdp opts");

        let empty_scripts: [String; 0] = [];
        assert_eq!(uc_opts.init_scripts(), empty_scripts);
        assert_eq!(cdp_opts.init_scripts(), empty_scripts);

        let uc_args = uc_opts.browser_args(Path::new("/tmp/uc-profile"));
        let cdp_args = cdp_opts.browser_args(Path::new("/tmp/cdp-profile"));
        assert!(
            uc_args
                .iter()
                .any(|a| a.contains("webrtc-ip-handling-policy"))
        );
        assert!(
            !cdp_args
                .iter()
                .any(|a| a.contains("webrtc-ip-handling-policy"))
        );
    }

    #[test]
    fn extract_sitemap_locs_parses_xml_entries() {
        use crate::crawler::extract_sitemap_locs;

        let xml = r#"
            <?xml version="1.0" encoding="UTF-8"?>
            <urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
              <url><loc>https://example.com/</loc></url>
              <url><loc> https://example.com/docs </loc></url>
              <url><loc></loc></url>
            </urlset>
        "#;
        let locs = extract_sitemap_locs(xml);
        assert_eq!(
            locs,
            vec!["https://example.com/", "https://example.com/docs"]
        );
    }

    #[test]
    fn extract_log_event_parses_log_and_console_events() {
        use crate::sessions::extract_log_event;

        let log_evt = extract_log_event(
            "Log.entryAdded",
            &serde_json::json!({
                "entry": {
                    "level": "warning",
                    "source": "network",
                    "text": "Mixed content blocked",
                    "url": "https://example.com/app.js",
                    "timestamp": 1_700_000_000_123.0
                }
            }),
        )
        .expect("log entry");
        assert_eq!(log_evt.level, "warning");
        assert_eq!(log_evt.source, "network");
        assert_eq!(log_evt.text, "Mixed content blocked");
        assert_eq!(log_evt.timestamp_ms, 1_700_000_000_123);

        let console_evt = extract_log_event(
            "Runtime.consoleAPICalled",
            &serde_json::json!({
                "type": "error",
                "args": [
                    { "value": "Uncaught" },
                    { "description": "TypeError: x" }
                ],
                "timestamp": 1_700_000_000_456.0
            }),
        )
        .expect("console entry");
        assert_eq!(console_evt.level, "error");
        assert_eq!(console_evt.source, "console");
        assert_eq!(console_evt.text, "Uncaught TypeError: x");
    }

    #[tokio::test]
    async fn dns_resolution_and_post_navigation_redirect_checks_block_private_targets() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

        use crate::validation::{check_resolved_ips, validate_post_navigation_url_with_policy};

        assert!(
            check_resolved_ips(
                "public.example",
                [IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))],
                LocalAccessPolicy::RestrictPrivate,
            )
            .is_ok()
        );

        let err = check_resolved_ips(
            "rebind.example",
            [
                IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
                IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
            ],
            LocalAccessPolicy::RestrictPrivate,
        )
        .expect_err("metadata IP must be rejected even alongside a public IP");
        assert_eq!(err.status_code(), StatusCode::FORBIDDEN);
        assert_eq!(err.code(), "restricted_target");

        let v6_err = check_resolved_ips(
            "ula.example",
            [IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1))],
            LocalAccessPolicy::RestrictPrivate,
        )
        .expect_err("IPv6 unique-local IP must be rejected");
        assert_eq!(v6_err.status_code(), StatusCode::FORBIDDEN);

        assert!(
            check_resolved_ips(
                "local.example",
                [IpAddr::V4(Ipv4Addr::LOCALHOST)],
                LocalAccessPolicy::AllowLocal,
            )
            .is_ok()
        );

        for redirected in [
            "http://127.0.0.1:8080/admin",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]/internal",
            "file:///etc/passwd",
        ] {
            let redirect_err = validate_post_navigation_url_with_policy(
                redirected,
                LocalAccessPolicy::RestrictPrivate,
            )
            .await
            .expect_err("restricted redirect target must fail with 403");
            assert_eq!(
                redirect_err.status_code(),
                StatusCode::FORBIDDEN,
                "redirect to {redirected} should return 403"
            );
        }
    }

    #[tokio::test]
    async fn update_session_state_does_not_set_dangling_active_id_for_deleted_session() {
        let manager = SessionManager::new();
        manager
            .update_session_state(
                "sess-deleted",
                "https://example.com".to_owned(),
                "Deleted".to_owned(),
            )
            .await;
        assert_eq!(manager.active_id().await, None);
        assert_eq!(manager.count().await, 0);
    }

    #[tokio::test]
    async fn unknown_explicit_session_id_returns_404_across_action_endpoints() {
        let app = test_app();

        let (shot_status, shot_err): (_, ApiErrorResponse) = post_json(
            &app,
            "/api/actions/screenshot",
            &ScreenshotRequest {
                session_id: Some("sess-missing".to_owned()),
                url: Some("https://example.com".to_owned()),
                filename: None,
            },
        )
        .await;
        assert_eq!(shot_status, StatusCode::NOT_FOUND);
        assert_eq!(shot_err.code, "session_not_found");

        let (captcha_status, captcha_err): (_, ApiErrorResponse) = post_json(
            &app,
            "/api/actions/solve-captcha",
            &SolveCaptchaRequest {
                session_id: Some("sess-missing".to_owned()),
                url: Some("https://example.com".to_owned()),
            },
        )
        .await;
        assert_eq!(captcha_status, StatusCode::NOT_FOUND);
        assert_eq!(captcha_err.code, "session_not_found");

        let (run_status, run_err): (_, ApiErrorResponse) = post_json(
            &app,
            "/api/actions/run",
            &ActionRunRequest {
                url: Some("https://example.com".to_owned()),
                session_id: Some("sess-missing".to_owned()),
                engine: None,
                persona: None,
                headless: None,
                proxy: None,
                action: None,
                selector: None,
                value: None,
            },
        )
        .await;
        assert_eq!(run_status, StatusCode::NOT_FOUND);
        assert_eq!(run_err.code, "session_not_found");
    }

    #[test]
    fn parse_navigation_status_extracts_valid_http_codes_without_hardcoding_200() {
        use crate::crawler::parse_navigation_status;

        assert_eq!(parse_navigation_status(Some(200)), 200);
        assert_eq!(parse_navigation_status(Some(404)), 404);
        assert_eq!(parse_navigation_status(Some(503)), 503);
        assert_eq!(parse_navigation_status(Some(0)), 0);
        assert_eq!(parse_navigation_status(Some(999)), 0);
        assert_eq!(parse_navigation_status(None), 0);
    }

    #[test]
    fn typescript_bindings_match_checked_in_types() {
        let types = specta::Types::default()
            .register::<ApiErrorResponse>()
            .register::<HealthResponse>()
            .register::<CreateSessionRequest>()
            .register::<SessionSummary>()
            .register::<SessionListResponse>()
            .register::<DeleteSessionResponse>()
            .register::<FocusSessionResponse>()
            .register::<ClearNetworkResponse>()
            .register::<NetworkEventView>()
            .register::<LogEventView>()
            .register::<NetworkEventsResponse>()
            .register::<ConvertRequest>()
            .register::<ConvertResponse>()
            .register::<DiagnosticView>()
            .register::<ExtractRequest>()
            .register::<MetadataView>()
            .register::<ExtractResponse>()
            .register::<TableView>()
            .register::<ActionRunRequest>()
            .register::<ActionRunResponse>()
            .register::<ScreenshotRequest>()
            .register::<ScreenshotResponse>()
            .register::<SolveCaptchaRequest>()
            .register::<SolveCaptchaResponse>()
            .register::<CrawlerRequest>()
            .register::<CrawledPage>()
            .register::<CrawlerResponse>();
        let remapped = specta_util::Remapper::new()
            .dangerous_bigints_as_number()
            .remap_types(types);
        let exporter = specta_typescript::Typescript::default();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/types.ts");
        if std::env::var_os("SB_UPDATE_TYPES").is_some() {
            exporter
                .export_to(&path, &remapped, specta_serde::Format)
                .expect("write src/types.ts via specta");
        }
        let rendered = exporter
            .export(&remapped, specta_serde::Format)
            .expect("render TypeScript bindings via specta");
        let existing = std::fs::read_to_string(&path).expect("read checked-in src/types.ts");
        assert_eq!(
            existing, rendered,
            "src/types.ts is out of date; run `mise run types` to regenerate via specta"
        );
    }
}
