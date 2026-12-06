//! Recent warnings and errors for user reports (#1685). The ring, the
//! previous-session capture and the excerpt live in
//! `explorer_platform::recent_errors` (#2044); the app chains its `RingLog`
//! into `tauri_plugin_log`'s dispatch target and serves the command.
pub(crate) use explorer_platform::recent_errors::{capture_previous_session, RingLog};

/// The redacted, bounded excerpt the report dialog previews (#1685).
#[tauri::command]
pub async fn recent_errors() -> String {
    explorer_platform::recent_errors::recent_errors().await
}

#[cfg(test)]
mod tests {
    use super::RingLog;

    #[test]
    fn lines_pass_through_a_formatted_dispatch_chain_with_a_single_prefix() {
        // The plugin formats at the top-level dispatch, so child targets get an
        // already-prefixed message (tauri-plugin-log builder).
        let (_, logger) = tauri_plugin_log::fern::Dispatch::new()
            .format(|out, message, record| {
                out.finish(format_args!(
                    "[12:00:00][{}][{}] {}",
                    record.target(),
                    record.level(),
                    message
                ))
            })
            .chain(
                tauri_plugin_log::fern::Dispatch::new()
                    .chain(Box::new(RingLog) as Box<dyn log::Log>),
            )
            .into_log();
        logger.log(
            &log::Record::builder()
                .level(log::Level::Error)
                .target("chain-test")
                .args(format_args!("chain-marker /home/alex/x"))
                .build(),
        );
        let held = explorer_platform::recent_errors::current_lines();
        let line = held
            .iter()
            .find(|line| line.contains("chain-marker"))
            .unwrap();
        assert_eq!(line.matches("[ERROR]").count(), 1, "{line}");
        assert!(
            line.starts_with("[12:00:00][chain-test][ERROR] chain-marker"),
            "{line}"
        );
    }
}
