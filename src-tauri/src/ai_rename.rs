//! Tauri command for AI rename suggestions; the Gemini CLI call lives in
//! `explorer_platform::ai_rename` (#145, #2036).
use crate::error::AppError;

#[tauri::command]
pub async fn ai_suggest_filenames(
    original_name: String,
    content_hint: Option<String>,
    count: u8,
    api_key: String,
) -> Result<Vec<String>, AppError> {
    explorer_platform::ai_rename::ai_suggest_filenames(original_name, content_hint, count, api_key)
        .await
}
