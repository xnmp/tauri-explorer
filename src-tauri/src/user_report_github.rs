//! Tauri commands for the optional direct GitHub submission of user reports
//! (#1455). The token store and the GitHub request live in
//! `explorer_platform::user_report_github` (#2044).
use explorer_platform::user_report::SubmitReportError;
use explorer_platform::user_report_github::{self as platform, ReportTokenState};

/// Whether a token is saved. The token itself never leaves the native side.
#[tauri::command]
pub async fn user_report_token_state() -> Result<ReportTokenState, SubmitReportError> {
    platform::user_report_token_state().await
}

#[tauri::command]
pub async fn save_user_report_token(token: String) -> Result<(), SubmitReportError> {
    platform::save_user_report_token(token).await
}

#[tauri::command]
pub async fn clear_user_report_token() -> Result<(), SubmitReportError> {
    platform::clear_user_report_token().await
}
