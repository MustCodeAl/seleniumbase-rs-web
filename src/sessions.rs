//! Live `sb_cdp::Browser` session manager, persona configuration, and CDP network capture.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use seleniumbase_rs::WebRtcPolicy;
use seleniumbase_rs::sb_cdp::{Browser, LaunchOptions, Page, Scroll, SolveOptions, State};
use seleniumbase_rs::tokio;
use seleniumbase_rs::tokio::sync::RwLock;
use serde::Serialize;
use tracing::warn;

use crate::error::ApiError;

const MAX_NETWORK_EVENTS: usize = 500;
const MAX_LOG_EVENTS: usize = 200;
const MAX_PENDING_REQUESTS: usize = 2048;
const ACTION_TIMEOUT: Duration = Duration::from_secs(10);
const UC_EVASION_INIT_SCRIPT: &str = r#"(() => {
  try {
    const proto = Object.getPrototypeOf(navigator);
    Object.defineProperty(proto, 'webdriver', { get: () => undefined, configurable: true });
  } catch (_) {}
  if (!window.chrome) {
    Object.defineProperty(window, 'chrome', {
      value: { runtime: {} },
      configurable: true,
    });
  }
  if (window.outerWidth === 0) {
    try {
      Object.defineProperty(window, 'outerWidth', { get: () => window.innerWidth || 1280, configurable: true });
      Object.defineProperty(window, 'outerHeight', { get: () => window.innerHeight || 800, configurable: true });
    } catch (_) {}
  }
})();"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineMode {
    Cdp,
    Uc,
}

impl EngineMode {
    /// Parses and validates an engine selector (`"cdp"` or `"uc"`).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::BadRequest`] when `engine` names `"webdriver"` or an unknown engine.
    pub fn parse(engine: Option<&str>) -> Result<Self, ApiError> {
        let raw = engine.unwrap_or("uc").trim().to_ascii_lowercase();
        match raw.as_str() {
            "" | "uc" => Ok(Self::Uc),
            "cdp" => Ok(Self::Cdp),
            "webdriver" => Err(ApiError::bad_request(
                "invalid_engine",
                "WebDriver engine is not enabled in Web Studio's Pure CDP SessionManager; select 'cdp' or 'uc'",
            )),
            other => Err(ApiError::bad_request(
                "invalid_engine",
                format!("Unsupported engine '{other}': expected 'cdp' or 'uc'"),
            )),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cdp => "cdp",
            Self::Uc => "uc",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserVisibility {
    Headless,
    Headed,
}

impl BrowserVisibility {
    pub fn from_headless_flag(headless: Option<bool>) -> Self {
        if headless.unwrap_or(true) {
            Self::Headless
        } else {
            Self::Headed
        }
    }

    pub fn is_headless(self) -> bool {
        matches!(self, Self::Headless)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct NetworkEventRecord {
    pub method: String,
    pub status: u16,
    pub url: String,
    pub resource_type: String,
    pub time_ms: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogEventRecord {
    pub level: String,
    pub source: String,
    pub text: String,
    pub url: String,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionInfoView {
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

#[derive(Clone)]
pub struct ManagedSession {
    pub id: String,
    pub engine: String,
    pub persona: String,
    pub headless: bool,
    pub browser: Browser,
    pub page: Page,
    pub current_url: String,
    pub title: String,
    pub created_at_epoch_ms: u64,
    pub network_events: Arc<RwLock<VecDeque<NetworkEventRecord>>>,
    pub log_events: Arc<RwLock<VecDeque<LogEventRecord>>>,
}

pub struct SessionTelemetry {
    pub network_events: Arc<RwLock<VecDeque<NetworkEventRecord>>>,
    pub log_events: Arc<RwLock<VecDeque<LogEventRecord>>>,
}

#[derive(Default)]
struct SessionRegistry {
    sessions: HashMap<String, ManagedSession>,
    active_id: Option<String>,
    next_seq: u64,
}

#[derive(Clone, Default)]
pub struct SessionManager {
    registry: Arc<RwLock<SessionRegistry>>,
}

pub struct PersonaSpec {
    pub key: &'static str,
    pub user_agent: &'static str,
    pub platform: &'static str,
    pub mobile: bool,
    pub window_size: (u32, u32),
}

pub fn resolve_persona(persona: Option<&str>) -> PersonaSpec {
    match persona
        .unwrap_or("windows")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "macos" | "mac" => PersonaSpec {
            key: "macos",
            user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            platform: "MacIntel",
            mobile: false,
            window_size: (1280, 800),
        },
        "linux" | "ubuntu" => PersonaSpec {
            key: "linux",
            user_agent: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            platform: "Linux x86_64",
            mobile: false,
            window_size: (1280, 800),
        },
        "android" => PersonaSpec {
            key: "android",
            user_agent: "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
            platform: "Linux armv8l",
            mobile: true,
            window_size: (390, 844),
        },
        "ios" | "iphone" => PersonaSpec {
            key: "ios",
            user_agent: "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1",
            platform: "iPhone",
            mobile: true,
            window_size: (390, 844),
        },
        _ => PersonaSpec {
            key: "windows",
            user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            platform: "Win32",
            mobile: false,
            window_size: (1280, 800),
        },
    }
}

pub fn build_launch_options(
    visibility: BrowserVisibility,
    engine: EngineMode,
    persona: Option<&str>,
    proxy: Option<&str>,
) -> Result<(LaunchOptions, PersonaSpec), ApiError> {
    let spec = resolve_persona(persona);
    let mut builder = LaunchOptions::builder()
        .headless(visibility.is_headless())
        .window_size(spec.window_size.0, spec.window_size.1)
        .user_agent(spec.user_agent)
        .platform(spec.platform)
        .mobile(spec.mobile);

    if engine == EngineMode::Uc {
        builder = builder
            .webrtc_policy(WebRtcPolicy::DisableNonProxiedUdp)
            .shield_webrtc(true)
            .no_tt(true)
            .init_script(UC_EVASION_INIT_SCRIPT);
    }

    if let Some(proxy_addr) = proxy.map(str::trim).filter(|val| !val.is_empty()) {
        builder = builder.proxy(proxy_addr);
    }

    let options = builder.build().map_err(|err| {
        ApiError::bad_gateway(
            "invalid_launch_options",
            "Invalid browser launch options",
            err,
        )
    })?;
    Ok((options, spec))
}

pub async fn launch_browser_with_persona(
    visibility: BrowserVisibility,
    engine: EngineMode,
    persona: Option<&str>,
    proxy: Option<&str>,
) -> Result<(Browser, PersonaSpec), ApiError> {
    let (options, spec) = build_launch_options(visibility, engine, persona, proxy)?;
    let browser = Browser::launch(options).await.map_err(|err| {
        ApiError::bad_gateway(
            "browser_launch_failed",
            "Failed to launch Chromium via sb_cdp",
            err,
        )
    })?;
    Ok((browser, spec))
}

pub async fn close_browser_logged(browser: &Browser, context_label: &str) {
    if let Err(err) = browser.close().await {
        warn!("Failed to close browser ({context_label}): {err}");
    }
}

fn epoch_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

pub fn extract_log_event(method: &str, params: &serde_json::Value) -> Option<LogEventRecord> {
    match method {
        "Log.entryAdded" => {
            let entry = &params["entry"];
            let text = entry["text"].as_str()?.trim();
            if text.is_empty() {
                return None;
            }
            let level = entry["level"].as_str().unwrap_or("info").to_owned();
            let source = entry["source"].as_str().unwrap_or("browser").to_owned();
            let url = entry["url"].as_str().unwrap_or_default().to_owned();
            let timestamp_ms = entry["timestamp"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map_or_else(epoch_now_ms, |v| {
                    // CDP timestamps are finite non-negative epoch milliseconds.
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "CDP timestamp validated finite and non-negative"
                    )]
                    let ms = v as u64;
                    ms
                });
            Some(LogEventRecord {
                level,
                source,
                text: text.to_owned(),
                url,
                timestamp_ms,
            })
        }
        "Runtime.consoleAPICalled" => {
            let level = params["type"].as_str().unwrap_or("log").to_owned();
            let args = params["args"].as_array()?;
            let parts: Vec<String> = args
                .iter()
                .filter_map(|arg| {
                    arg["value"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| arg["description"].as_str().map(str::to_owned))
                        .or_else(|| {
                            let val = &arg["value"];
                            if val.is_null() {
                                None
                            } else {
                                Some(val.to_string())
                            }
                        })
                })
                .collect();
            if parts.is_empty() {
                return None;
            }
            let timestamp_ms = params["timestamp"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map_or_else(epoch_now_ms, |v| {
                    // CDP timestamps are finite non-negative epoch milliseconds.
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "CDP timestamp validated finite and non-negative"
                    )]
                    let ms = v as u64;
                    ms
                });
            Some(LogEventRecord {
                level,
                source: "console".to_owned(),
                text: parts.join(" "),
                url: String::new(),
                timestamp_ms,
            })
        }
        _ => None,
    }
}

async fn push_bounded<T>(buffer: &RwLock<VecDeque<T>>, max_len: usize, item: T) {
    let mut guard = buffer.write().await;
    if guard.len() >= max_len {
        guard.pop_front();
    }
    guard.push_back(item);
}

pub async fn spawn_network_listener(page: &Page) -> SessionTelemetry {
    let buffer = Arc::new(RwLock::new(VecDeque::with_capacity(MAX_NETWORK_EVENTS)));
    let log_buffer = Arc::new(RwLock::new(VecDeque::with_capacity(MAX_LOG_EVENTS)));
    for domain in ["Network.enable", "Log.enable", "Runtime.enable"] {
        if let Err(err) = page.execute(domain, serde_json::json!({})).await {
            warn!("{domain} failed on page {}: {}", page.id(), err);
        }
    }
    let mut events = page.events();
    let sink = Arc::clone(&buffer);
    let log_sink = Arc::clone(&log_buffer);

    tokio::spawn(async move {
        struct PendingReq {
            method: String,
            url: String,
            resource_type: String,
            started_at: Instant,
        }

        let mut pending: HashMap<String, PendingReq> = HashMap::new();
        while let Some(event) = events.next().await {
            if let Some(entry) = extract_log_event(event.method.as_str(), &event.params) {
                push_bounded(&log_sink, MAX_LOG_EVENTS, entry).await;
                continue;
            }
            match event.method.as_str() {
                "Network.requestWillBeSent" => {
                    let Some(request_id) = event.params["requestId"].as_str() else {
                        continue;
                    };
                    if pending.len() >= MAX_PENDING_REQUESTS {
                        pending.clear();
                    }
                    let method = event.params["request"]["method"]
                        .as_str()
                        .unwrap_or("GET")
                        .to_owned();
                    let url = event.params["request"]["url"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    let resource_type = event.params["type"]
                        .as_str()
                        .unwrap_or("other")
                        .to_ascii_lowercase();
                    pending.insert(
                        request_id.to_owned(),
                        PendingReq {
                            method,
                            url,
                            resource_type,
                            started_at: Instant::now(),
                        },
                    );
                }
                "Network.responseReceived" => {
                    let request_id = event.params["requestId"].as_str().unwrap_or_default();
                    let req = pending.remove(request_id);
                    let status = event.params["response"]["status"]
                        .as_u64()
                        .and_then(|val| u16::try_from(val).ok())
                        .unwrap_or(200);
                    let url = event.params["response"]["url"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| req.as_ref().map(|r| r.url.clone()))
                        .unwrap_or_default();
                    let resource_type = event.params["type"]
                        .as_str()
                        .map(str::to_ascii_lowercase)
                        .or_else(|| req.as_ref().map(|r| r.resource_type.clone()))
                        .unwrap_or_else(|| "other".to_owned());
                    let size = event.params["response"]["encodedDataLength"]
                        .as_u64()
                        .unwrap_or(0);
                    let time_ms = req
                        .as_ref()
                        .map(|r| u64::try_from(r.started_at.elapsed().as_millis()).unwrap_or(0))
                        .unwrap_or(0);
                    let method = req.map_or_else(|| "GET".to_owned(), |r| r.method);

                    push_bounded(
                        &sink,
                        MAX_NETWORK_EVENTS,
                        NetworkEventRecord {
                            method,
                            status,
                            url,
                            resource_type,
                            time_ms,
                            size,
                        },
                    )
                    .await;
                }
                "Network.loadingFailed" => {
                    let request_id = event.params["requestId"].as_str().unwrap_or_default();
                    if let Some(req) = pending.remove(request_id) {
                        let time_ms =
                            u64::try_from(req.started_at.elapsed().as_millis()).unwrap_or(0);
                        push_bounded(
                            &sink,
                            MAX_NETWORK_EVENTS,
                            NetworkEventRecord {
                                method: req.method,
                                status: 0,
                                url: req.url,
                                resource_type: req.resource_type,
                                time_ms,
                                size: 0,
                            },
                        )
                        .await;
                    }
                }
                _ => {}
            }
        }
    });

    SessionTelemetry {
        network_events: buffer,
        log_events: log_buffer,
    }
}

impl SessionManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn count(&self) -> usize {
        self.registry.read().await.sessions.len()
    }

    pub async fn active_id(&self) -> Option<String> {
        self.registry.read().await.active_id.clone()
    }

    pub async fn list_summaries(&self) -> (Option<String>, Vec<SessionInfoView>) {
        let guard = self.registry.read().await;
        let active = guard.active_id.clone();
        let mut items = Vec::with_capacity(guard.sessions.len());
        for session in guard.sessions.values() {
            let count = session.network_events.read().await.len();
            items.push(SessionInfoView {
                id: session.id.clone(),
                engine: session.engine.clone(),
                persona: session.persona.clone(),
                headless: session.headless,
                current_url: session.current_url.clone(),
                title: session.title.clone(),
                created_at_epoch_ms: session.created_at_epoch_ms,
                network_events_count: count,
                is_active: active.as_deref() == Some(session.id.as_str()),
            });
        }
        items.sort_by_key(|a| a.created_at_epoch_ms);
        (active, items)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Internal registration struct construction"
    )]
    pub async fn register_session(
        &self,
        engine: EngineMode,
        persona: String,
        visibility: BrowserVisibility,
        browser: Browser,
        page: Page,
        current_url: String,
        title: String,
        telemetry: SessionTelemetry,
    ) -> SessionInfoView {
        let mut guard = self.registry.write().await;
        guard.next_seq += 1;
        let id = format!("sess-{:04}", guard.next_seq);
        let created_at_epoch_ms = epoch_now_ms();
        let events_count = telemetry.network_events.read().await.len();
        let headless = visibility.is_headless();
        let engine_str = engine.as_str().to_owned();

        let session = ManagedSession {
            id: id.clone(),
            engine: engine_str.clone(),
            persona: persona.clone(),
            headless,
            browser,
            page,
            current_url: current_url.clone(),
            title: title.clone(),
            created_at_epoch_ms,
            network_events: telemetry.network_events,
            log_events: telemetry.log_events,
        };
        guard.sessions.insert(id.clone(), session);
        guard.active_id = Some(id.clone());

        SessionInfoView {
            id,
            engine: engine_str,
            persona,
            headless,
            current_url,
            title,
            created_at_epoch_ms,
            network_events_count: events_count,
            is_active: true,
        }
    }

    pub async fn resolve_session(&self, requested_id: Option<&str>) -> Option<ManagedSession> {
        let guard = self.registry.read().await;
        let target_id = requested_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .or(guard.active_id.as_deref())?;
        guard.sessions.get(target_id).cloned()
    }

    pub async fn update_session_state(&self, id: &str, current_url: String, title: String) {
        let mut guard = self.registry.write().await;
        if let Some(session) = guard.sessions.get_mut(id) {
            session.current_url = current_url;
            session.title = title;
        }
        guard.active_id = Some(id.to_owned());
    }

    pub async fn close_session(&self, id: &str) -> Result<bool, ApiError> {
        let removed = {
            let mut guard = self.registry.write().await;
            let entry = guard.sessions.remove(id);
            if guard.active_id.as_deref() == Some(id) {
                guard.active_id = guard.sessions.keys().next().cloned();
            }
            entry
        };

        let Some(session) = removed else {
            return Ok(false);
        };

        session.browser.close().await.map_err(|err| {
            ApiError::bad_gateway(
                "session_close_failed",
                format!("Failed to close browser session '{id}'"),
                err,
            )
        })?;
        Ok(true)
    }

    pub async fn telemetry_for(
        &self,
        id: Option<&str>,
    ) -> Option<(String, Vec<NetworkEventRecord>, Vec<LogEventRecord>)> {
        let session = self.resolve_session(id).await?;
        let events: Vec<NetworkEventRecord> = session
            .network_events
            .read()
            .await
            .iter()
            .cloned()
            .collect();
        let logs: Vec<LogEventRecord> = session.log_events.read().await.iter().cloned().collect();
        Some((session.id, events, logs))
    }
}

pub struct StepExecutionResult {
    pub message: String,
    pub output: Option<String>,
}

pub async fn execute_page_action(
    page: &Page,
    action: &str,
    selector: Option<&str>,
    value: Option<&str>,
) -> Result<StepExecutionResult, ApiError> {
    let require_selector = || -> Result<&str, ApiError> {
        selector
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ApiError::bad_request(
                    "missing_selector",
                    format!("Action '{action}' requires a non-empty 'selector'"),
                )
            })
    };

    match action {
        "click" => {
            let sel = require_selector()?;
            page.locator(sel)
                .with_timeout(ACTION_TIMEOUT)
                .click()
                .await
                .map_err(|err| ApiError::bad_gateway("action_failed", "Click failed", err))?;
            Ok(StepExecutionResult {
                message: format!("Clicked selector '{sel}'"),
                output: None,
            })
        }
        "fill" => {
            let sel = require_selector()?;
            let text = value.unwrap_or_default();
            page.locator(sel)
                .with_timeout(ACTION_TIMEOUT)
                .fill(text)
                .await
                .map_err(|err| ApiError::bad_gateway("action_failed", "Fill failed", err))?;
            Ok(StepExecutionResult {
                message: format!("Filled selector '{sel}'"),
                output: None,
            })
        }
        "type" => {
            let sel = require_selector()?;
            let text = value.unwrap_or_default();
            page.locator(sel)
                .with_timeout(ACTION_TIMEOUT)
                .type_text(text)
                .await
                .map_err(|err| ApiError::bad_gateway("action_failed", "Type failed", err))?;
            Ok(StepExecutionResult {
                message: format!("Typed into selector '{sel}'"),
                output: None,
            })
        }
        "text" => {
            let sel = require_selector()?;
            let extracted = page
                .locator(sel)
                .with_timeout(ACTION_TIMEOUT)
                .text()
                .await
                .map_err(|err| ApiError::bad_gateway("action_failed", "Read text failed", err))?;
            Ok(StepExecutionResult {
                message: format!("Read text from '{sel}'"),
                output: Some(extracted),
            })
        }
        "wait" => {
            let sel = require_selector()?;
            page.locator(sel)
                .with_timeout(ACTION_TIMEOUT)
                .wait_for(State::Visible)
                .await
                .map_err(|err| ApiError::bad_gateway("action_failed", "Wait failed", err))?;
            Ok(StepExecutionResult {
                message: format!("Selector '{sel}' is visible"),
                output: None,
            })
        }
        "assert_text" => {
            let sel = require_selector()?;
            let expected = value.unwrap_or_default();
            page.locator(sel)
                .expect()
                .timeout(ACTION_TIMEOUT)
                .to_contain_text(expected)
                .await
                .map_err(|err| ApiError::bad_gateway("action_failed", "Assert text failed", err))?;
            Ok(StepExecutionResult {
                message: format!("Verified '{sel}' contains '{expected}'"),
                output: None,
            })
        }
        "assert_element" => {
            let sel = require_selector()?;
            page.locator(sel)
                .expect()
                .timeout(ACTION_TIMEOUT)
                .to_be_visible()
                .await
                .map_err(|err| {
                    ApiError::bad_gateway("action_failed", "Assert element failed", err)
                })?;
            Ok(StepExecutionResult {
                message: format!("Verified selector '{sel}' is visible"),
                output: None,
            })
        }
        "scroll_down" => {
            page.scroll(Scroll::PageDown(0.8))
                .await
                .map_err(|err| ApiError::bad_gateway("action_failed", "Scroll down failed", err))?;
            Ok(StepExecutionResult {
                message: "Scrolled viewport down".to_owned(),
                output: None,
            })
        }
        "scroll_up" => {
            page.scroll(Scroll::PageUp(0.8))
                .await
                .map_err(|err| ApiError::bad_gateway("action_failed", "Scroll up failed", err))?;
            Ok(StepExecutionResult {
                message: "Scrolled viewport up".to_owned(),
                output: None,
            })
        }
        "solve" => {
            let solved = page
                .solve_captcha_with(&SolveOptions::default())
                .await
                .map_err(|err| {
                    ApiError::bad_gateway("action_failed", "Captcha solver failed", err)
                })?;
            let msg = match solved {
                Some(info) => format!("Solved {} ({info})", info.captcha),
                None => "No supported CAPTCHA challenge detected on page".to_owned(),
            };
            Ok(StepExecutionResult {
                message: msg,
                output: None,
            })
        }
        other => Err(ApiError::bad_request(
            "unsupported_action",
            format!("Unsupported action '{other}'"),
        )),
    }
}
