//! Tauri command for user reports (#1455). Validation, assembly, attachments
//! and the relay transport live in `explorer_platform::user_report` (#2044);
//! the app supplies the report window's scale factor and its own version.
pub(crate) use explorer_platform::user_report::{
    attachment_from_clipboard_files, attachment_from_image_bytes, clipboard_video_media_type,
    ReportAttachment, ReportDiagnostic, ReportSubmission, SubmitReportError, SubmittedUserReport,
};

/// Scale factor of the focused window (the one the report was written in),
/// falling back to any window. Parked warm windows are hidden, never focused.
fn report_window_scale(app: &tauri::AppHandle) -> Option<f64> {
    use tauri::Manager;
    let windows = app.webview_windows();
    windows
        .values()
        .find(|window| window.is_focused().unwrap_or(false))
        .or_else(|| windows.values().next())
        .and_then(|window| window.scale_factor().ok())
}

// The arguments are the renderer's IPC contract; `app` is injected by Tauri.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn submit_user_report(
    app: tauri::AppHandle,
    title: String,
    body: String,
    kind: String,
    contact: Option<String>,
    attachments: Option<Vec<ReportAttachment>>,
    diagnostics: Option<Vec<ReportDiagnostic>>,
    use_github_token: Option<bool>,
) -> Result<SubmittedUserReport, SubmitReportError> {
    let submission = ReportSubmission {
        title,
        body,
        kind,
        contact,
        attachments,
        diagnostics,
        use_github_token,
    };
    explorer_platform::user_report::submit_user_report(
        submission,
        || report_window_scale(&app),
        env!("CARGO_PKG_VERSION"),
    )
    .await
}
