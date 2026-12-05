//! Tauri command for AI destination suggestions; the Gemini CLI call lives
//! in `explorer_platform::ai_organize` (#158, #2036).
use crate::error::AppError;

#[tauri::command]
pub async fn ai_suggest_destination(
    file_name: String,
    content_hint: Option<String>,
    candidates: Vec<String>,
    count: u8,
    api_key: String,
) -> Result<Vec<String>, AppError> {
    explorer_platform::ai_organize::ai_suggest_destination(
        file_name,
        content_hint,
        candidates,
        count,
        api_key,
    )
    .await
}
