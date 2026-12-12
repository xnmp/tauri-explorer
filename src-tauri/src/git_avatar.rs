//! Git Graph author avatars (ADR 0027).
//!
//! Resolution and the disk cache live in the platform crate
//! (`explorer_platform::git_avatar`, #2089); this Tauri command forwards to
//! the platform function of the same name.

/// A bounded, validated data URI for `email`'s avatar, or `None` for the
/// row's deterministic local fallback.
#[tauri::command]
pub async fn git_author_avatar(email: String, gravatar_enabled: bool) -> Option<String> {
    explorer_platform::git_avatar::git_author_avatar(email, gravatar_enabled).await
}
