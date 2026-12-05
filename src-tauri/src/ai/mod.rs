//! Tauri commands for the host-owned AI text and agent service. The service
//! itself lives in `explorer_platform::ai` (#2036); these wrappers supply the
//! window identities, the window-closed owner checks and the
//! `ai:text-configuration-changed` emission.
use domain::{Check, Result};
use explorer_platform::ai::{
    self as platform, AgentDescribe, AgentResult, Describe, OwnerCheck, TextResult,
};
pub(crate) use explorer_platform::ai::{
    cancel_all, cancel_caller, configuration_revision, credentials, domain, image_migration,
    migrate_summary, observe_configuration_revision, write_trace_config,
};
use serde_json::Value;
use std::sync::Arc;
use tauri::Emitter;

fn emit_configuration_changed(app: tauri::AppHandle) -> impl FnOnce(Value) {
    move |payload| {
        let _ = app.emit("ai:text-configuration-changed", payload);
    }
}
#[tauri::command]
pub async fn ai_connections_read() -> Result<Value> {
    platform::ai_connections_read().await
}
#[tauri::command]
pub async fn ai_connections_save(
    app: tauri::AppHandle,
    configuration: Value,
    expected_revision: u64,
) -> Result<Value> {
    platform::ai_connections_save(
        configuration,
        expected_revision,
        emit_configuration_changed(app),
    )
    .await
}
#[tauri::command]
pub async fn ai_connection_set_credential(
    app: tauri::AppHandle,
    profile_id: String,
    key: String,
    expected_revision: u64,
) -> Result<Value> {
    platform::ai_connection_set_credential(
        profile_id,
        key,
        expected_revision,
        emit_configuration_changed(app),
    )
    .await
}
#[tauri::command]
pub async fn ai_connection_clear_credential(
    app: tauri::AppHandle,
    profile_id: String,
    expected_revision: u64,
) -> Result<Value> {
    platform::ai_connection_clear_credential(
        profile_id,
        expected_revision,
        emit_configuration_changed(app),
    )
    .await
}
#[tauri::command]
pub async fn ai_connection_check(profile_id: String) -> Result<Check> {
    platform::ai_connection_check(profile_id).await
}
#[tauri::command]
pub async fn ai_connection_test(
    window: tauri::Window,
    profile_id: String,
    request_id: String,
    expected_configuration_revision: u64,
) -> Result<TextResult> {
    platform::ai_connection_test(
        format!("settings:{}", window.label()),
        profile_id,
        request_id,
        expected_configuration_revision,
        window_owner(&window),
    )
    .await
}
#[tauri::command]
pub async fn ai_connection_cancel_test(window: tauri::Window, request_id: String) -> Result<bool> {
    Ok(platform::cancel(
        &format!("settings:{}", window.label()),
        &request_id,
    ))
}
fn window_owner(window: &tauri::Window) -> OwnerCheck {
    use tauri::Manager;
    let app = window.app_handle().clone();
    let label = window.label().to_owned();
    Arc::new(move || app.get_webview_window(&label).is_none())
}
/// Whether the default text profile is enabled and locally usable. Consumers
/// check this before assembling any request content. Bounded like the plugin
/// facade: a profile check that never returns (a locked Secret Service, a
/// stalled CLI probe) must reach the AI filter as an error, not leave it
/// waiting without feedback (#1522).
#[tauri::command]
pub async fn ai_text_describe(window: tauri::Window) -> Result<Describe> {
    platform::describe_owned(window_owner(&window)).await
}
/// Generate with the default text profile on behalf of a core window feature.
/// `expected_configuration_revision` pins the profile the caller described.
#[tauri::command]
pub async fn ai_text_generate(
    window: tauri::Window,
    request_id: String,
    instructions: String,
    input: String,
    max_output_tokens: u32,
    expected_configuration_revision: Option<u64>,
) -> Result<TextResult> {
    platform::ai_text_generate(
        platform::window_caller(window.label()),
        window_owner(&window),
        request_id,
        instructions,
        input,
        max_output_tokens,
        expected_configuration_revision,
    )
    .await
}
#[tauri::command]
pub async fn ai_text_cancel(window: tauri::Window, request_id: String) -> Result<bool> {
    Ok(platform::cancel(
        &platform::window_caller(window.label()),
        &request_id,
    ))
}
/// Whether a configured CLI connection can run folder-agent jobs, its models
/// (the default is the cheapest) and how far its reads are confined.
#[tauri::command]
pub async fn ai_agent_describe(window: tauri::Window) -> Result<AgentDescribe> {
    platform::describe_agent_owned(window_owner(&window)).await
}
/// Run one folder-agent job: the CLI starts in `folder` with read-only file
/// tools and answers `instructions` about the files it chooses to read.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn ai_agent_run(
    window: tauri::Window,
    request_id: String,
    folder: String,
    instructions: String,
    input: String,
    model: Option<String>,
    max_output_tokens: u32,
    timeout_ms: Option<u64>,
    max_turns: Option<u32>,
    expected_configuration_revision: Option<u64>,
) -> Result<AgentResult> {
    platform::ai_agent_run(
        platform::agent_caller(window.label()),
        window_owner(&window),
        request_id,
        folder,
        instructions,
        input,
        model,
        max_output_tokens,
        timeout_ms,
        max_turns,
        expected_configuration_revision,
    )
    .await
}
#[tauri::command]
pub async fn ai_agent_cancel(window: tauri::Window, request_id: String) -> Result<bool> {
    Ok(platform::cancel(
        &platform::agent_caller(window.label()),
        &request_id,
    ))
}

/// The config watcher reports only committed AI connection file names.
#[cfg(test)]
mod tests {
    #[test]
    fn ai_configuration_watch_observes_only_committed_file_names() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path();
        assert_eq!(
            crate::config_watch::watched_config_name(path, &path.join("ai-connections.json")),
            Some("ai-connections.json".into())
        );
        assert_eq!(
            crate::config_watch::watched_config_name(path, &path.join(".ai-connections.lock")),
            None
        );
        assert_eq!(
            crate::config_watch::watched_config_name(path, &path.join(".tmp-ai-connections.json")),
            None
        );
    }
}
