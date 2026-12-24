//! Bind address, SSRF-safe URL validation, and confined artifact path helpers.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

use url::{Host, Url};

use crate::error::ApiError;

pub const DEFAULT_BIND_HOST: &str = "127.0.0.1";
pub const DEFAULT_BIND_PORT: u16 = 8080;
pub const LATEST_LOGS_DIR: &str = "latest_logs";
pub const DEFAULT_SCREENSHOT_FILENAME: &str = "latest_screenshot.png";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalAccessPolicy {
    RestrictPrivate,
    AllowLocal,
}

/// Resolves the `(host, port)` socket address from `SB_WEB_HOST` and `SB_WEB_PORT`.
pub fn resolve_bind_addr() -> std::io::Result<(String, u16)> {
    let host = std::env::var("SB_WEB_HOST").ok();
    let port = std::env::var("SB_WEB_PORT").ok();
    resolve_bind_addr_from(host.as_deref(), port.as_deref())
}

pub fn resolve_bind_addr_from(
    host: Option<&str>,
    port: Option<&str>,
) -> std::io::Result<(String, u16)> {
    let resolved_host = match host.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value.to_owned(),
        None => DEFAULT_BIND_HOST.to_owned(),
    };

    let resolved_port = match port.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => raw
            .parse::<u16>()
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err))?,
        None => DEFAULT_BIND_PORT,
    };

    if resolved_port == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "SB_WEB_PORT must be between 1 and 65535",
        ));
    }

    Ok((resolved_host, resolved_port))
}

/// Validates a user-supplied URL for outbound browser navigation, rejecting non-`http(s)`
/// schemes and loopback/private/link-local/metadata SSRF targets unless `SB_WEB_ALLOW_LOCAL_URLS=1`.
pub fn validate_public_http_url(raw: &str) -> Result<Url, ApiError> {
    let policy = local_access_policy_from_env();
    validate_http_url_with_policy(raw, policy)
}

pub fn validate_http_url_with_policy(
    raw: &str,
    policy: LocalAccessPolicy,
) -> Result<Url, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request(
            "invalid_url",
            "URL must not be empty",
        ));
    }

    let parsed = Url::parse(trimmed).map_err(|err| {
        ApiError::bad_request_with_source("invalid_url", format!("Invalid URL '{trimmed}'"), err)
    })?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(ApiError::bad_request(
            "invalid_url",
            format!("Unsupported URL scheme '{scheme}': only http and https are allowed"),
        ));
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ApiError::bad_request(
            "invalid_url",
            "URLs containing embedded credentials are not allowed",
        ));
    }

    let Some(host) = parsed.host() else {
        return Err(ApiError::bad_request(
            "invalid_url",
            "URL must include a valid host",
        ));
    };

    if policy == LocalAccessPolicy::RestrictPrivate && is_restricted_host(&host) {
        return Err(ApiError::bad_request(
            "invalid_url",
            format!(
                "Target host '{host}' is restricted (loopback, private, or link-local address)"
            ),
        ));
    }

    Ok(parsed)
}

fn local_access_policy_from_env() -> LocalAccessPolicy {
    let allowed = std::env::var("SB_WEB_ALLOW_LOCAL_URLS")
        .map(|val| {
            matches!(
                val.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false);
    if allowed {
        LocalAccessPolicy::AllowLocal
    } else {
        LocalAccessPolicy::RestrictPrivate
    }
}

fn is_restricted_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
            {
                return true;
            }
            if let Ok(ip) = lower.parse::<IpAddr>() {
                return is_restricted_ip(ip);
            }
            false
        }
        Host::Ipv4(ip) => is_restricted_ipv4(*ip),
        Host::Ipv6(ip) => is_restricted_ipv6(*ip),
    }
}

fn is_restricted_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_restricted_ipv4(v4),
        IpAddr::V6(v6) => is_restricted_ipv6(v6),
    }
}

fn is_restricted_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || is_cgnat
}

fn is_restricted_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped_v4) = ip.to_ipv4_mapped() {
        return is_restricted_ipv4(mapped_v4);
    }
    let segments = ip.segments();
    let is_unique_local = (segments[0] & 0xfe00) == 0xfc00;
    let is_link_local = (segments[0] & 0xffc0) == 0xfe80;
    ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || is_unique_local || is_link_local
}

/// Checks whether two parsed HTTP(S) URLs share the same scheme, host, and effective port.
pub fn is_same_origin(base: &Url, candidate: &Url) -> bool {
    base.scheme() == candidate.scheme()
        && base.host_str() == candidate.host_str()
        && base.port_or_known_default() == candidate.port_or_known_default()
}

/// Validates and confines a screenshot filename under `latest_logs/`.
pub fn confine_screenshot_path(
    requested_name: Option<&str>,
) -> Result<(PathBuf, String), ApiError> {
    let raw = requested_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(DEFAULT_SCREENSHOT_FILENAME);

    if raw.contains('/') || raw.contains('\\') || raw.contains("..") || raw.contains('\0') {
        return Err(ApiError::bad_request(
            "invalid_filename",
            "Screenshot filename must be a plain file name without path separators",
        ));
    }

    let valid_chars = raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !valid_chars || raw.starts_with('.') {
        return Err(ApiError::bad_request(
            "invalid_filename",
            "Screenshot filename may only contain ASCII letters, numbers, '-', '_', and '.'",
        ));
    }

    let filename = if raw.ends_with(".png") {
        raw.to_owned()
    } else {
        format!("{raw}.png")
    };

    let rel_path = format!("{LATEST_LOGS_DIR}/{filename}");
    let full_path = Path::new(LATEST_LOGS_DIR).join(&filename);
    Ok((full_path, rel_path))
}
