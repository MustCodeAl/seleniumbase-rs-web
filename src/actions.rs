//! Selector and viewport step action execution over `sb_cdp::Page`.

use std::time::Duration;

use seleniumbase_rs::sb_cdp::{Page, Scroll, SolveOptions, State};

use crate::error::ApiError;

const ACTION_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct StepExecutionResult {
    pub message: String,
    pub output: Option<String>,
}

fn require_selector<'a>(action: &str, selector: Option<&'a str>) -> Result<&'a str, ApiError> {
    selector
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ApiError::bad_request(
                "missing_selector",
                format!("Action '{action}' requires a non-empty 'selector'"),
            )
        })
}

async fn execute_extended_action(
    page: &Page,
    action: &str,
    selector: Option<&str>,
    value: Option<&str>,
) -> Result<StepExecutionResult, ApiError> {
    match action {
        "assert_text" => {
            let sel = require_selector(action, selector)?;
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
            let sel = require_selector(action, selector)?;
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

pub async fn execute_page_action(
    page: &Page,
    action: &str,
    selector: Option<&str>,
    value: Option<&str>,
) -> Result<StepExecutionResult, ApiError> {
    match action {
        "click" => {
            let sel = require_selector(action, selector)?;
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
            let sel = require_selector(action, selector)?;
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
            let sel = require_selector(action, selector)?;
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
            let sel = require_selector(action, selector)?;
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
            let sel = require_selector(action, selector)?;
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
        _ => execute_extended_action(page, action, selector, value).await,
    }
}
