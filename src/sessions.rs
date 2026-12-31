//! Live `sb_cdp::Browser` session manager, persona configuration, and CDP network capture.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use seleniumbase_rs::WebRtcPolicy;
use seleniumbase_rs::sb_cdp::{Browser, LaunchOptions, Page};
use seleniumbase_rs::tokio;
use seleniumbase_rs::tokio::sync::{RwLock, Semaphore, SemaphorePermit};
use serde::Serialize;
use tracing::warn;

use crate::error::ApiError;

const MAX_NETWORK_EVENTS: usize = 500;
const MAX_LOG_EVENTS: usize = 200;
const MAX_PENDING_REQUESTS: usize = 2048;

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

    pub const fn is_headless(self) -> bool {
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

impl std::fmt::Debug for ManagedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManagedSession")
            .field("id", &self.id)
            .field("engine", &self.engine)
            .field("persona", &self.persona)
            .field("headless", &self.headless)
            .field("current_url", &self.current_url)
            .field("title", &self.title)
            .field("created_at_epoch_ms", &self.created_at_epoch_ms)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct SessionTelemetry {
    pub network_events: Arc<RwLock<VecDeque<NetworkEventRecord>>>,
    pub log_events: Arc<RwLock<VecDeque<LogEventRecord>>>,
}

pub struct NewSessionRegistration {
    pub engine: EngineMode,
    pub persona: String,
    pub visibility: BrowserVisibility,
    pub browser: Browser,
    pub page: Page,
    pub current_url: String,
    pub title: String,
    pub telemetry: SessionTelemetry,
}

impl std::fmt::Debug for NewSessionRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewSessionRegistration")
            .field("engine", &self.engine)
            .field("persona", &self.persona)
            .field("visibility", &self.visibility)
            .field("current_url", &self.current_url)
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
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

impl std::fmt::Debug for SessionManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionManager").finish_non_exhaustive()
    }
}

#[derive(Debug)]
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
            .omit_test_type(true);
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

pub async fn acquire_ad_hoc_browser_permit(
    semaphore: &Semaphore,
) -> Result<SemaphorePermit<'_>, ApiError> {
    semaphore.acquire().await.map_err(|err| {
        ApiError::bad_gateway(
            "browser_capacity_unavailable",
            "Ad-hoc browser concurrency limiter is closed",
            err,
        )
    })
}

pub async fn close_browser_logged(browser: &Browser, context_label: &str) {
    if let Err(err) = browser.close().await {
        warn!("Failed to close browser ({context_label}): {err}");
    }
}

fn epoch_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Converts a finite, non-negative `f64` to `u64` (truncating toward zero and
/// saturating at `u64::MAX`) using IEEE-754 bit fields without lossy `as` casts.
fn finite_non_neg_f64_to_u64(value: f64) -> u64 {
    const EXP_BIAS: u64 = 1023;
    const MANTISSA_BITS: u64 = 52;
    const MANTISSA_MASK: u64 = (1 << MANTISSA_BITS) - 1;
    const IMPLICIT_BIT: u64 = 1 << MANTISSA_BITS;

    let bits = value.to_bits();
    let raw_exp = (bits >> MANTISSA_BITS) & 0x7ff;
    let Some(exp) = raw_exp.checked_sub(EXP_BIAS) else {
        return 0;
    };
    if exp >= 64 {
        return u64::MAX;
    }
    let mantissa = (bits & MANTISSA_MASK) | IMPLICIT_BIT;
    if let Some(shift) = exp.checked_sub(MANTISSA_BITS) {
        mantissa << shift
    } else {
        mantissa >> (MANTISSA_BITS - exp)
    }
}

fn cdp_timestamp_to_ms(value: &serde_json::Value) -> u64 {
    value
        .as_u64()
        .or_else(|| {
            value
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(finite_non_neg_f64_to_u64)
        })
        .unwrap_or_else(epoch_now_ms)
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
            let timestamp_ms = cdp_timestamp_to_ms(&entry["timestamp"]);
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
            let timestamp_ms = cdp_timestamp_to_ms(&params["timestamp"]);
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

struct PendingReq {
    method: String,
    url: String,
    resource_type: String,
    started_at: Instant,
}

async fn handle_network_event(
    method: &str,
    params: &serde_json::Value,
    pending: &mut HashMap<String, PendingReq>,
    sink: &RwLock<VecDeque<NetworkEventRecord>>,
) {
    match method {
        "Network.requestWillBeSent" => {
            let Some(request_id) = params["requestId"].as_str() else {
                return;
            };
            if pending.len() >= MAX_PENDING_REQUESTS {
                pending.clear();
            }
            let req_method = params["request"]["method"]
                .as_str()
                .unwrap_or("GET")
                .to_owned();
            let url = params["request"]["url"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let resource_type = params["type"]
                .as_str()
                .unwrap_or("other")
                .to_ascii_lowercase();
            pending.insert(
                request_id.to_owned(),
                PendingReq {
                    method: req_method,
                    url,
                    resource_type,
                    started_at: Instant::now(),
                },
            );
        }
        "Network.responseReceived" => {
            let request_id = params["requestId"].as_str().unwrap_or_default();
            let (req_method, req_url, req_resource_type, time_ms) = match pending.remove(request_id)
            {
                Some(req) => (
                    Some(req.method),
                    Some(req.url),
                    Some(req.resource_type),
                    u64::try_from(req.started_at.elapsed().as_millis()).unwrap_or(0),
                ),
                None => (None, None, None, 0),
            };
            let status = params["response"]["status"]
                .as_u64()
                .and_then(|val| u16::try_from(val).ok())
                .unwrap_or(200);
            let url = params["response"]["url"]
                .as_str()
                .map(str::to_owned)
                .or(req_url)
                .unwrap_or_default();
            let resource_type = params["type"]
                .as_str()
                .map(str::to_ascii_lowercase)
                .or(req_resource_type)
                .unwrap_or_else(|| "other".to_owned());
            let size = params["response"]["encodedDataLength"]
                .as_u64()
                .unwrap_or(0);
            let req_method = req_method.unwrap_or_else(|| "GET".to_owned());

            push_bounded(
                sink,
                MAX_NETWORK_EVENTS,
                NetworkEventRecord {
                    method: req_method,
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
            let request_id = params["requestId"].as_str().unwrap_or_default();
            if let Some(req) = pending.remove(request_id) {
                let time_ms = u64::try_from(req.started_at.elapsed().as_millis()).unwrap_or(0);
                push_bounded(
                    sink,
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

pub async fn spawn_network_listener(page: &Page) -> SessionTelemetry {
    let buffer = Arc::new(RwLock::new(VecDeque::with_capacity(MAX_NETWORK_EVENTS)));
    let log_buffer = Arc::new(RwLock::new(VecDeque::with_capacity(MAX_LOG_EVENTS)));
    let (net_res, log_res, runtime_res) = tokio::join!(
        page.execute("Network.enable", serde_json::json!({})),
        page.execute("Log.enable", serde_json::json!({})),
        page.execute("Runtime.enable", serde_json::json!({})),
    );
    for (domain, res) in [
        ("Network.enable", net_res),
        ("Log.enable", log_res),
        ("Runtime.enable", runtime_res),
    ] {
        if let Err(err) = res {
            warn!("{domain} failed on page {}: {err}", page.id());
        }
    }
    let mut events = page.events();
    let sink = Arc::clone(&buffer);
    let log_sink = Arc::clone(&log_buffer);

    tokio::spawn(async move {
        let mut pending: HashMap<String, PendingReq> = HashMap::new();
        while let Some(event) = events.next().await {
            if let Some(entry) = extract_log_event(event.method.as_str(), &event.params) {
                push_bounded(&log_sink, MAX_LOG_EVENTS, entry).await;
                continue;
            }
            handle_network_event(event.method.as_str(), &event.params, &mut pending, &sink).await;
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

    pub async fn register_session(&self, registration: NewSessionRegistration) -> SessionInfoView {
        let NewSessionRegistration {
            engine,
            persona,
            visibility,
            browser,
            page,
            current_url,
            title,
            telemetry,
        } = registration;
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
            guard.active_id = Some(id.to_owned());
        }
    }

    pub async fn focus_session(&self, id: &str) -> bool {
        let mut guard = self.registry.write().await;
        if guard.sessions.contains_key(id) {
            guard.active_id = Some(id.to_owned());
            true
        } else {
            false
        }
    }

    pub async fn clear_telemetry(&self, id: &str) -> bool {
        let session = {
            let guard = self.registry.read().await;
            guard.sessions.get(id).cloned()
        };
        let Some(session) = session else {
            return false;
        };
        session.network_events.write().await.clear();
        session.log_events.write().await.clear();
        true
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

    pub async fn close_all(&self) -> usize {
        let sessions = {
            let mut guard = self.registry.write().await;
            guard.active_id = None;
            std::mem::take(&mut guard.sessions)
        };
        let count = sessions.len();
        for (id, session) in sessions {
            close_browser_logged(&session.browser, &format!("shutdown {id}")).await;
        }
        count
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
