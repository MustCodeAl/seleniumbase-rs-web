//! Typed API error wrapper preserving error source chains and HTTP status mapping.

use std::fmt;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::ApiErrorResponse;

#[derive(Debug)]
pub enum ApiError {
    BadRequest {
        code: &'static str,
        message: String,
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    },
    Forbidden {
        code: &'static str,
        message: String,
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    },
    NotFound {
        code: &'static str,
        message: String,
    },
    BadGateway {
        code: &'static str,
        context: String,
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    },
}

impl ApiError {
    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self::BadRequest {
            code,
            message: message.into(),
            source: None,
        }
    }

    pub fn bad_request_with_source<E>(
        code: &'static str,
        message: impl Into<String>,
        source: E,
    ) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Self::BadRequest {
            code,
            message: message.into(),
            source: Some(Box::new(source)),
        }
    }

    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::Forbidden {
            code,
            message: message.into(),
            source: None,
        }
    }

    pub fn forbidden_with_source<E>(
        code: &'static str,
        message: impl Into<String>,
        source: E,
    ) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Self::Forbidden {
            code,
            message: message.into(),
            source: Some(Box::new(source)),
        }
    }

    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::NotFound {
            code,
            message: message.into(),
        }
    }

    pub fn bad_gateway<E>(code: &'static str, context: impl Into<String>, source: E) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Self::BadGateway {
            code,
            context: context.into(),
            source: Some(Box::new(source)),
        }
    }

    pub fn bad_gateway_msg(code: &'static str, context: impl Into<String>) -> Self {
        Self::BadGateway {
            code,
            context: context.into(),
            source: None,
        }
    }

    pub const fn code(&self) -> &'static str {
        match self {
            Self::BadRequest { code, .. }
            | Self::Forbidden { code, .. }
            | Self::NotFound { code, .. }
            | Self::BadGateway { code, .. } => code,
        }
    }

    pub const fn status_code(&self) -> StatusCode {
        match self {
            Self::BadRequest { .. } => StatusCode::BAD_REQUEST,
            Self::Forbidden { .. } => StatusCode::FORBIDDEN,
            Self::NotFound { .. } => StatusCode::NOT_FOUND,
            Self::BadGateway { .. } => StatusCode::BAD_GATEWAY,
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRequest {
                message,
                source: Some(err),
                ..
            }
            | Self::Forbidden {
                message,
                source: Some(err),
                ..
            } => write!(f, "{message}: {err}"),
            Self::BadRequest {
                message,
                source: None,
                ..
            }
            | Self::Forbidden {
                message,
                source: None,
                ..
            }
            | Self::NotFound { message, .. } => f.write_str(message),
            Self::BadGateway {
                context,
                source: Some(err),
                ..
            } => write!(f, "{context}: {err}"),
            Self::BadGateway {
                context,
                source: None,
                ..
            } => f.write_str(context),
        }
    }
}

impl std::error::Error for ApiError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::BadRequest {
                source: Some(err), ..
            }
            | Self::Forbidden {
                source: Some(err), ..
            }
            | Self::BadGateway {
                source: Some(err), ..
            } => Some(err.as_ref()),
            _ => None,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status_code();
        let body = ApiErrorResponse {
            error: self.to_string(),
            code: self.code().to_owned(),
            status: status.as_u16(),
        };
        (status, Json(body)).into_response()
    }
}
