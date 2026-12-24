//! Typed API error wrapper preserving error source chains and HTTP status mapping.

use std::fmt;

use actix_web::{HttpResponse, ResponseError, http::StatusCode};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
    pub code: String,
    pub status: u16,
}

#[derive(Debug)]
pub enum ApiError {
    BadRequest {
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

    pub fn code(&self) -> &'static str {
        match self {
            Self::BadRequest { code, .. }
            | Self::NotFound { code, .. }
            | Self::BadGateway { code, .. } => code,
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
            } => write!(f, "{message}: {err}"),
            Self::BadRequest {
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
            | Self::BadGateway {
                source: Some(err), ..
            } => Some(err.as_ref()),
            _ => None,
        }
    }
}

impl ResponseError for ApiError {
    fn status_code(&self) -> StatusCode {
        match self {
            Self::BadRequest { .. } => StatusCode::BAD_REQUEST,
            Self::NotFound { .. } => StatusCode::NOT_FOUND,
            Self::BadGateway { .. } => StatusCode::BAD_GATEWAY,
        }
    }

    fn error_response(&self) -> HttpResponse {
        let status = self.status_code();
        HttpResponse::build(status).json(ErrorBody {
            error: self.to_string(),
            code: self.code().to_owned(),
            status: status.as_u16(),
        })
    }
}
