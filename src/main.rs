//! SeleniumBase-RS Web Studio Backend
//! Actix-Web server providing live `sb_cdp` session management, visual automation studio,
//! HTML extraction, script-to-Rust conversion, crawling, and isolated multi-login execution.

mod crawler;
mod error;
mod extract;
mod handlers;
mod sessions;
mod validation;

use actix_cors::Cors;
use actix_files::Files;
use actix_web::{App, HttpServer, web};
use seleniumbase_rs_plugin_extractor::html::PageMetadata;
use serde::{Deserialize, Serialize};
use tracing::{Level, info};
use tracing_subscriber::FmtSubscriber;
use tsync::tsync;

use crate::handlers::configure_api_routes;
use crate::sessions::{LogEventRecord, NetworkEventRecord, SessionInfoView, SessionManager};
use crate::validation::resolve_bind_addr;

#[derive(Clone)]
pub struct AppState {
    pub sessions: SessionManager,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct ApiErrorResponse {
    pub error: String,
    pub code: String,
    pub status: u16,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub engine: String,
    pub active_sessions: usize,
    pub active_session_id: Option<String>,
}

#[tsync]
#[derive(Deserialize, Serialize)]
pub struct CreateSessionRequest {
    pub url: Option<String>,
    pub engine: Option<String>,
    pub persona: Option<String>,
    pub headless: Option<bool>,
    pub proxy: Option<String>,
}

#[tsync]
#[derive(Serialize, Deserialize)]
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

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct SessionListResponse {
    pub active_session_id: Option<String>,
    pub sessions: Vec<SessionSummary>,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct DeleteSessionResponse {
    pub closed: bool,
    pub id: String,
}

#[tsync]
#[derive(Clone, Serialize, Deserialize)]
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

#[tsync]
#[derive(Clone, Serialize, Deserialize)]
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

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct NetworkEventsResponse {
    pub session_id: Option<String>,
    pub events: Vec<NetworkEventView>,
    pub total_bytes: u64,
    #[serde(default)]
    pub logs: Vec<LogEventView>,
}

#[tsync]
#[derive(Deserialize, Serialize)]
pub struct ConvertRequest {
    pub source: String,
    pub language: Option<String>,
    #[serde(default = "default_test_name")]
    pub test_name: String,
}

fn default_test_name() -> String {
    "web_converted_test".to_string()
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct ConvertResponse {
    pub rust: String,
    pub diagnostics: Vec<DiagnosticView>,
    pub is_complete: bool,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct DiagnosticView {
    pub line: usize,
    pub severity: String,
    pub message: String,
}

#[tsync]
#[derive(Deserialize, Serialize)]
pub struct ExtractRequest {
    pub url: Option<String>,
    pub html: Option<String>,
    pub session_id: Option<String>,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct MetadataView {
    pub title: Option<String>,
    pub description: Option<String>,
    pub keywords: Vec<String>,
    pub canonical_url: Option<String>,
    pub favicon: Option<String>,
    pub author: Option<String>,
    pub language: Option<String>,
    pub charset: Option<String>,
    pub og_title: Option<String>,
    pub og_description: Option<String>,
    pub og_image: Option<String>,
    pub og_url: Option<String>,
    pub og_type: Option<String>,
    pub og_site_name: Option<String>,
    pub twitter_card: Option<String>,
    pub twitter_title: Option<String>,
    pub twitter_description: Option<String>,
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

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct ExtractResponse {
    pub markdown: String,
    pub tables: Vec<TableView>,
    pub metadata: Option<MetadataView>,
    pub html_bytes: usize,
    pub markdown_bytes: usize,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct TableView {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[tsync]
#[derive(Deserialize, Serialize)]
pub struct ActionRunRequest {
    pub url: Option<String>,
    pub session_id: Option<String>,
    pub engine: Option<String>,
    pub persona: Option<String>,
    pub headless: Option<bool>,
    pub proxy: Option<String>,
    pub action: Option<String>,
    pub selector: Option<String>,
    pub value: Option<String>,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct ActionRunResponse {
    pub success: bool,
    pub session_id: String,
    pub url: String,
    pub title: String,
    pub status: u16,
    pub elapsed_ms: u64,
    pub message: String,
    pub output: Option<String>,
    pub network_events: Vec<NetworkEventView>,
}

#[tsync]
#[derive(Deserialize, Serialize)]
pub struct ScreenshotRequest {
    pub session_id: Option<String>,
    pub url: Option<String>,
    pub filename: Option<String>,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct ScreenshotResponse {
    pub success: bool,
    pub session_id: Option<String>,
    pub path: String,
    pub bytes: usize,
    pub image_base64: String,
    pub data_url: String,
}

#[tsync]
#[derive(Deserialize, Serialize)]
pub struct SolveCaptchaRequest {
    pub session_id: Option<String>,
    pub url: Option<String>,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct SolveCaptchaResponse {
    pub success: bool,
    pub solved: bool,
    pub session_id: Option<String>,
    pub captcha: Option<String>,
    pub evidence: Option<String>,
    pub attempts: u32,
    pub message: String,
}

#[tsync]
#[derive(Deserialize, Serialize)]
pub struct CrawlerRequest {
    pub url: String,
    pub max_depth: Option<usize>,
    pub max_pages: Option<usize>,
    pub same_origin: Option<bool>,
    pub use_sitemap: Option<bool>,
}

#[tsync]
#[derive(Debug, Serialize, Deserialize)]
pub struct CrawledPage {
    pub url: String,
    pub depth: usize,
    pub title: String,
    pub links_count: usize,
    pub status: u16,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct CrawlerResponse {
    pub pages_count: usize,
    pub frontier_remaining: usize,
    pub sitemap_urls_discovered: usize,
    pub urls: Vec<String>,
    pub pages: Vec<CrawledPage>,
}

#[tsync]
#[derive(Clone, Deserialize, Serialize)]
pub struct MultiLoginAccountRequest {
    pub username: String,
    pub role: String,
    pub os: String,
    pub password: Option<String>,
    pub username_selector: Option<String>,
    pub password_selector: Option<String>,
    pub submit_selector: Option<String>,
}

#[tsync]
#[derive(Deserialize, Serialize)]
pub struct MultiLoginRunRequest {
    pub url: String,
    pub engine: Option<String>,
    pub accounts: Vec<MultiLoginAccountRequest>,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct MultiLoginSessionResult {
    pub username: String,
    pub role: String,
    pub os: String,
    pub context_id: String,
    pub authenticated: bool,
    pub status_code: u16,
    pub cookies: Vec<CookieView>,
    pub elapsed_ms: u64,
    pub message: String,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct CookieView {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
}

#[tsync]
#[derive(Serialize, Deserialize)]
pub struct MultiLoginRunResponse {
    pub total_accounts: usize,
    pub successful_logins: usize,
    pub sessions: Vec<MultiLoginSessionResult>,
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let subscriber = FmtSubscriber::builder()
        .with_max_level(Level::INFO)
        .finish();
    let _ = tracing::subscriber::set_global_default(subscriber);

    let (host, port) = resolve_bind_addr()?;
    let state = web::Data::new(AppState {
        sessions: SessionManager::new(),
    });
    info!("SeleniumBase-RS Web Studio running at http://{host}:{port}");

    HttpServer::new(move || {
        App::new()
            .app_data(state.clone())
            .wrap(Cors::permissive())
            .configure(configure_api_routes)
            .service(Files::new("/", "./public").index_file("index.html"))
    })
    .bind((host.as_str(), port))?
    .run()
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::{App, http::StatusCode, test as actix_test};

    use crate::extract::{markdown_from_html, metadata_from_html, tables_from_html};
    use crate::validation::{
        confine_screenshot_path, resolve_bind_addr_from, validate_public_http_url,
    };

    fn test_app_state() -> web::Data<AppState> {
        web::Data::new(AppState {
            sessions: SessionManager::new(),
        })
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
        assert!(validate_public_http_url("https://example.com/path?a=1").is_ok());
        assert!(validate_public_http_url("http://example.com:8080").is_ok());

        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<h1>x</h1>",
            "ftp://example.com/resource",
            "http://127.0.0.1:8080",
            "http://localhost/admin",
            "http://169.254.169.254/latest/meta-data/",
            "http://10.0.0.5/",
            "http://192.168.1.1/",
            "http://[::1]/",
        ] {
            assert!(
                validate_public_http_url(bad).is_err(),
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

    #[actix_web::test]
    async fn health_and_session_lifecycle_endpoints_work_offline() {
        let app = actix_test::init_service(
            App::new()
                .app_data(test_app_state())
                .configure(configure_api_routes),
        )
        .await;

        let health_req = actix_test::TestRequest::get()
            .uri("/api/health")
            .to_request();
        let health_res: HealthResponse =
            actix_test::call_and_read_body_json(&app, health_req).await;
        assert_eq!(health_res.status, "ok");
        assert_eq!(health_res.engine, "sb_cdp");
        assert_eq!(health_res.active_sessions, 0);

        let list_req = actix_test::TestRequest::get()
            .uri("/api/sessions")
            .to_request();
        let list_res: SessionListResponse =
            actix_test::call_and_read_body_json(&app, list_req).await;
        assert!(list_res.sessions.is_empty());
        assert!(list_res.active_session_id.is_none());

        let del_req = actix_test::TestRequest::delete()
            .uri("/api/sessions/sess-9999")
            .to_request();
        let del_res = actix_test::call_service(&app, del_req).await;
        assert_eq!(del_res.status(), StatusCode::NOT_FOUND);

        let net_req = actix_test::TestRequest::get()
            .uri("/api/network/events")
            .to_request();
        let net_res: NetworkEventsResponse =
            actix_test::call_and_read_body_json(&app, net_req).await;
        assert!(net_res.events.is_empty());
        assert_eq!(net_res.total_bytes, 0);
    }

    #[actix_web::test]
    async fn extract_and_importer_endpoints_process_payloads_offline() {
        let app = actix_test::init_service(
            App::new()
                .app_data(test_app_state())
                .configure(configure_api_routes),
        )
        .await;

        let md_req = actix_test::TestRequest::post()
            .uri("/api/extract/markdown")
            .set_json(ExtractRequest {
                url: None,
                html: Some("<h1>Hello</h1><p>World</p>".to_owned()),
                session_id: None,
            })
            .to_request();
        let md_res: ExtractResponse = actix_test::call_and_read_body_json(&app, md_req).await;
        assert!(md_res.markdown.contains("# Hello"));
        assert!(md_res.markdown.contains("World"));

        let table_req = actix_test::TestRequest::post()
            .uri("/api/extract/tables")
            .set_json(ExtractRequest {
                url: None,
                html: Some("<table><tr><th>Col</th></tr><tr><td>Val</td></tr></table>".to_owned()),
                session_id: None,
            })
            .to_request();
        let table_res: ExtractResponse = actix_test::call_and_read_body_json(&app, table_req).await;
        assert_eq!(table_res.tables.len(), 1);
        assert_eq!(table_res.tables[0].headers, vec!["Col"]);
        assert_eq!(table_res.tables[0].rows, vec![vec!["Val"]]);

        let meta_req = actix_test::TestRequest::post()
            .uri("/api/extract/metadata")
            .set_json(ExtractRequest {
                url: None,
                html: Some("<html><head><title>Meta Demo</title></head></html>".to_owned()),
                session_id: None,
            })
            .to_request();
        let meta_res: ExtractResponse = actix_test::call_and_read_body_json(&app, meta_req).await;
        assert_eq!(
            meta_res.metadata.and_then(|m| m.title).as_deref(),
            Some("Meta Demo")
        );

        let convert_req = actix_test::TestRequest::post()
            .uri("/api/importer/convert")
            .set_json(ConvertRequest {
                source: "from seleniumbase import BaseCase\nclass T(BaseCase):\n    def test_a(self):\n        self.open('https://example.com')".to_owned(),
                language: Some("python".to_owned()),
                test_name: "converted_offline".to_owned(),
            })
            .to_request();
        let convert_res: ConvertResponse =
            actix_test::call_and_read_body_json(&app, convert_req).await;
        assert!(convert_res.rust.contains("example.com"));

        let bad_action = actix_test::TestRequest::post()
            .uri("/api/actions/run")
            .set_json(ActionRunRequest {
                url: Some("file:///etc/passwd".to_owned()),
                session_id: None,
                engine: None,
                persona: None,
                headless: None,
                proxy: None,
                action: None,
                selector: None,
                value: None,
            })
            .to_request();
        let bad_res = actix_test::call_service(&app, bad_action).await;
        assert_eq!(bad_res.status(), StatusCode::BAD_REQUEST);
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

        assert!(!uc_opts.init_scripts().is_empty());
        assert!(cdp_opts.init_scripts().is_empty());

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
                    "timestamp": 1700000000123.0
                }
            }),
        )
        .expect("log entry");
        assert_eq!(log_evt.level, "warning");
        assert_eq!(log_evt.source, "network");
        assert_eq!(log_evt.text, "Mixed content blocked");
        assert_eq!(log_evt.timestamp_ms, 1700000000123);

        let console_evt = extract_log_event(
            "Runtime.consoleAPICalled",
            &serde_json::json!({
                "type": "error",
                "args": [
                    { "value": "Uncaught" },
                    { "description": "TypeError: x" }
                ],
                "timestamp": 1700000000456.0
            }),
        )
        .expect("console entry");
        assert_eq!(console_evt.level, "error");
        assert_eq!(console_evt.source, "console");
        assert_eq!(console_evt.text, "Uncaught TypeError: x");
    }

    #[actix_web::test]
    async fn multi_login_rejects_invalid_engine_offline() {
        let app = actix_test::init_service(
            App::new()
                .app_data(test_app_state())
                .configure(configure_api_routes),
        )
        .await;

        let req = actix_test::TestRequest::post()
            .uri("/api/multi-login/run")
            .set_json(MultiLoginRunRequest {
                url: "https://example.com/login".to_owned(),
                engine: Some("webdriver".to_owned()),
                accounts: vec![MultiLoginAccountRequest {
                    username: "alice".to_owned(),
                    role: "ADMIN".to_owned(),
                    os: "windows".to_owned(),
                    password: None,
                    username_selector: None,
                    password_selector: None,
                    submit_selector: None,
                }],
            })
            .to_request();
        let res = actix_test::call_service(&app, req).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}
