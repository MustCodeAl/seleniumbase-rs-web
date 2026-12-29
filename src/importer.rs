//! Script-to-Rust importer endpoint logic for Python, Playwright, Puppeteer, and Recorder JSON.

use axum::Json;
use seleniumbase_rs::utilities::importer::{
    ImportDiagnostic, ImportSeverity, ScriptImportOptions, ScriptLanguage, import_playwright,
    import_puppeteer, pyconv,
};

use crate::error::ApiError;
use crate::{ConvertRequest, ConvertResponse, DiagnosticView};

fn map_diagnostics(diagnostics: Vec<ImportDiagnostic>) -> Vec<DiagnosticView> {
    diagnostics
        .into_iter()
        .map(|d| DiagnosticView {
            line: d.line,
            severity: format!("{:?}", d.severity),
            message: d.message,
        })
        .collect()
}

/// Converts a Selenium, SeleniumBase, Playwright, Puppeteer, or Chrome Recorder script into Rust.
///
/// # Errors
///
/// Returns [`ApiError`] when the source payload is empty or script import fails.
pub fn convert_code(payload: ConvertRequest) -> Result<Json<ConvertResponse>, ApiError> {
    if payload.source.trim().is_empty() {
        return Err(ApiError::bad_request(
            "empty_source",
            "Source script must not be empty",
        ));
    }

    let test_name = if payload.test_name.trim().is_empty() {
        "converted_test".to_owned()
    } else {
        payload.test_name
    };
    let lang = payload.language.as_deref().unwrap_or("python");
    match lang {
        "playwright" | "playwright-js" | "playwright-ts" | "puppeteer" | "recorder-json" => {
            let explicit_language = match lang {
                "playwright-ts" => Some(ScriptLanguage::TypeScript),
                "playwright-js" => Some(ScriptLanguage::JavaScript),
                "recorder-json" => Some(ScriptLanguage::RecorderJson),
                _ => None,
            };
            let options = ScriptImportOptions {
                language: explicit_language,
                test_name,
            };
            let (import_res, label) = if lang.starts_with("playwright") {
                (
                    import_playwright(&payload.source, &options),
                    "Playwright import failed",
                )
            } else {
                (
                    import_puppeteer(&payload.source, &options),
                    "Puppeteer import failed",
                )
            };
            let result = import_res
                .map_err(|err| ApiError::bad_request_with_source("import_failed", label, err))?;
            let is_complete = result.is_complete();
            Ok(Json(ConvertResponse {
                rust: result.rust,
                diagnostics: map_diagnostics(result.diagnostics),
                is_complete,
            }))
        }
        _ => {
            // Converts SeleniumBase (`BaseCase`, `SB`, `sb_cdp`) and raw Selenium WebDriver
            // Python scripts directly via `pyconv::convert`.
            let converted = pyconv::convert(&payload.source, &test_name);
            let is_complete = !converted
                .diagnostics
                .iter()
                .any(|d| d.severity == ImportSeverity::Error);

            Ok(Json(ConvertResponse {
                rust: converted.rust,
                diagnostics: map_diagnostics(converted.diagnostics),
                is_complete,
            }))
        }
    }
}
