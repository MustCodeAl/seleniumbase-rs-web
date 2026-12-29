//! Bind address, SSRF-safe URL validation, and confined artifact path helpers.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use seleniumbase_rs::{is_loopback_host, is_public_ip, tokio};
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
    let resolved_host = host
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map_or_else(|| DEFAULT_BIND_HOST.to_owned(), str::to_owned);

    let resolved_port = port
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map_or(Ok(DEFAULT_BIND_PORT), |raw| {
            raw.parse::<u16>()
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err))
        })?;

    if resolved_port == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "SB_WEB_PORT must be between 1 and 65535",
        ));
    }

    Ok((resolved_host, resolved_port))
}

/// Verifies that every resolved IP address for `host` is allowed under `policy`.
pub fn check_resolved_ips(
    host: &str,
    ips: impl IntoIterator<Item = IpAddr>,
    policy: LocalAccessPolicy,
) -> Result<(), ApiError> {
    if policy == LocalAccessPolicy::AllowLocal {
        return Ok(());
    }
    for ip in ips {
        if is_restricted_ip(ip) {
            return Err(ApiError::forbidden(
                "restricted_target",
                format!("Target host '{host}' resolved to restricted address '{ip}'"),
            ));
        }
    }
    Ok(())
}

/// Resolves DNS for `url` and rejects any loopback, private, link-local, or metadata IP
/// under [`LocalAccessPolicy::RestrictPrivate`].
pub async fn verify_resolved_host(url: &Url, policy: LocalAccessPolicy) -> Result<(), ApiError> {
    if policy == LocalAccessPolicy::AllowLocal {
        return Ok(());
    }
    let Some(host) = url.host() else {
        return Err(ApiError::bad_request(
            "invalid_url",
            "URL must include a valid host",
        ));
    };
    match host {
        Host::Ipv4(ip) => check_resolved_ips(&ip.to_string(), [IpAddr::V4(ip)], policy),
        Host::Ipv6(ip) => check_resolved_ips(&ip.to_string(), [IpAddr::V6(ip)], policy),
        Host::Domain(domain) => {
            let port = url.port_or_known_default().unwrap_or(80);
            let addrs = tokio::net::lookup_host((domain, port))
                .await
                .map_err(|err| {
                    ApiError::bad_gateway(
                        "dns_resolution_failed",
                        format!("Failed to resolve host '{domain}'"),
                        err,
                    )
                })?;
            let ips: Vec<IpAddr> = addrs.map(|addr| addr.ip()).collect();
            if ips.is_empty() {
                return Err(ApiError::bad_gateway_msg(
                    "dns_resolution_failed",
                    format!("Host '{domain}' resolved to no IP addresses"),
                ));
            }
            check_resolved_ips(domain, ips, policy)
        }
    }
}

/// Validates a user-supplied URL syntactically and resolves its host via DNS before navigation.
pub async fn validate_public_http_url_resolved(raw: &str) -> Result<Url, ApiError> {
    let policy = local_access_policy_from_env();
    validate_http_url_resolved_with_policy(raw, policy).await
}

/// Validates `raw` syntactically and verifies all DNS-resolved IPs under `policy`.
pub async fn validate_http_url_resolved_with_policy(
    raw: &str,
    policy: LocalAccessPolicy,
) -> Result<Url, ApiError> {
    let parsed = validate_http_url_with_policy(raw, policy)?;
    verify_resolved_host(&parsed, policy).await?;
    Ok(parsed)
}

/// Re-validates the final browser URL after navigation, returning `403 Forbidden` if a
/// redirect landed on a restricted or non-HTTP(S) target.
pub async fn validate_post_navigation_url(raw: &str) -> Result<Url, ApiError> {
    let policy = local_access_policy_from_env();
    validate_post_navigation_url_with_policy(raw, policy).await
}

/// Policy-parameterized post-navigation URL check for redirect SSRF defense.
pub async fn validate_post_navigation_url_with_policy(
    raw: &str,
    policy: LocalAccessPolicy,
) -> Result<Url, ApiError> {
    let parsed = validate_http_url_with_policy(raw, policy).map_err(|err| {
        ApiError::forbidden_with_source(
            "restricted_redirect",
            "Navigation redirected to a restricted target",
            err,
        )
    })?;
    verify_resolved_host(&parsed, policy)
        .await
        .map_err(|err| match err {
            ApiError::Forbidden { .. } => err,
            other => ApiError::forbidden_with_source(
                "restricted_redirect",
                "Navigation redirected to an unverified target",
                other,
            ),
        })?;
    Ok(parsed)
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

pub fn local_access_policy_from_env() -> LocalAccessPolicy {
    let allowed = std::env::var("SB_WEB_ALLOW_LOCAL_URLS").is_ok_and(|val| {
        matches!(
            val.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    });
    if allowed {
        LocalAccessPolicy::AllowLocal
    } else {
        LocalAccessPolicy::RestrictPrivate
    }
}

fn is_restricted_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => {
            let trimmed = domain.trim_end_matches('.');
            is_loopback_host(trimmed)
                || trimmed.rsplit_once('.').is_some_and(|(_, tld)| {
                    tld.eq_ignore_ascii_case("localhost")
                        || tld.eq_ignore_ascii_case("local")
                        || tld.eq_ignore_ascii_case("internal")
                })
                || trimmed.parse::<IpAddr>().is_ok_and(is_restricted_ip)
        }
        Host::Ipv4(ip) => is_restricted_ip(IpAddr::V4(*ip)),
        Host::Ipv6(ip) => is_restricted_ip(IpAddr::V6(*ip)),
    }
}

fn is_restricted_ip(ip: IpAddr) -> bool {
    let canonical = ip.to_canonical();
    !is_public_ip(canonical)
        || canonical.is_multicast()
        || matches!(
            canonical,
            IpAddr::V4(v4) if v4.is_broadcast() || v4.is_documentation()
        )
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

    let filename = if Path::new(raw)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        raw.to_owned()
    } else {
        format!("{raw}.png")
    };

    let rel_path = format!("{LATEST_LOGS_DIR}/{filename}");
    let full_path = Path::new(LATEST_LOGS_DIR).join(filename);
    Ok((full_path, rel_path))
}
