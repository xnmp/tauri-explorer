//! The shell's platform ports against the real shared services (ADR 0033),
//! in a private XDG profile: `model::ai::Platform` over
//! `explorer_platform::ai` with a loopback OpenAI-compatible fake (no
//! network, no credential, never the OS keyring), and
//! `model::plugins::Platform` listing an installed-package index. The
//! profile is process-wide, so one test drives every case in order.
//!
//! The profile is redirected with `config_paths::ConfigRootOverride`, not
//! `XDG_CONFIG_HOME`: macOS and Windows ignore that variable, so this runs on
//! every platform without reaching the user's real profile.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use explorer_gpui::model::ai::{OwnerCheck, Platform as Ai, TextRequest, TextService};
use explorer_gpui::model::plugins::{Packages, Platform as Plugins};
use serde_json::json;

/// Answers every POST with one chat completion and records the bodies.
fn loopback() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = bodies.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&body).into());
            let reply = json!({
                "id": "x", "object": "chat.completion", "model": "fixture",
                "choices": [{"index": 0, "finish_reason": "stop",
                    "message": {"role": "assistant", "content": "{\"names\":[\"a.txt\"]}"}}]
            })
            .to_string();
            let mut out = stream;
            let _ = write!(
                out,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                reply.len(),
                reply
            );
        }
    });
    (port, bodies)
}

fn open() -> OwnerCheck {
    Arc::new(|| false)
}

#[test]
fn the_shell_ports_drive_the_real_shared_services_in_a_private_profile() {
    let base = tempfile::tempdir().unwrap();
    // Before any platform call: the services resolve their roots once.
    let _profile =
        explorer_platform::config_paths::ConfigRootOverride::new(base.path().join("config"));
    // Belt and braces for anything that still reads the environment (data
    // and cache dirs on Linux); a credential is never asked for.
    std::env::set_var("XDG_CONFIG_HOME", base.path().join("config"));
    std::env::set_var("XDG_DATA_HOME", base.path().join("data"));
    std::env::set_var("XDG_CACHE_HOME", base.path().join("cache"));
    std::env::remove_var("DBUS_SESSION_BUS_ADDRESS");
    explorer_gpui::model::platform::install();

    // ── AI: a loopback profile without a credential ──────────────────────
    let (port, bodies) = loopback();
    let ai = Ai;
    let current = futures::executor::block_on(ai.read()).expect("read");
    let revision = current["revision"].as_u64().unwrap();
    let config = json!({
        "schemaVersion": 1, "revision": revision, "enabled": true,
        "defaultProfileId": "loop",
        "profiles": [{
            "id": "loop", "name": "Loopback", "model": "fixture", "timeoutMs": 10000,
            "transport": "openai-chat-completions",
            "baseUrl": format!("http://127.0.0.1:{port}/v1"),
            "allowInsecureHttp": false, "credential": {"kind": "none"}
        }]
    });
    let saved = futures::executor::block_on(ai.save(config, revision)).expect("save");
    assert_eq!(saved["profiles"][0]["id"], "loop");
    let described = futures::executor::block_on(ai.describe(open())).expect("describe");
    assert!(described.available, "{described:?}");
    let text = futures::executor::block_on(ai.generate(
        explorer_gpui::model::ai::window_caller(1),
        open(),
        TextRequest {
            request_id: "r1".into(),
            instructions: "Filter the listing".into(),
            input: "Request: text files".into(),
            max_output_tokens: 64,
            expected_revision: Some(described.revision),
        },
    ))
    .expect("generate");
    assert_eq!(text, "{\"names\":[\"a.txt\"]}");
    assert!(bodies.lock().unwrap()[0].contains("Filter the listing"));
    // A closed window's request never reaches the provider.
    let closed: OwnerCheck = Arc::new(|| true);
    let refused = futures::executor::block_on(ai.generate(
        explorer_gpui::model::ai::window_caller(1),
        closed,
        TextRequest {
            request_id: "r2".into(),
            instructions: "x".into(),
            input: "y".into(),
            max_output_tokens: 8,
            expected_revision: None,
        },
    ))
    .unwrap_err();
    assert!(refused.cancelled(), "{refused:?}");
    assert_eq!(bodies.lock().unwrap().len(), 1);
    // A save pinned to an old revision is refused, not merged.
    let stale = futures::executor::block_on(ai.save(saved.clone(), revision)).unwrap_err();
    assert!(!stale.message.is_empty());

    // ── Packages: the shared index, read as the Plugins dialog lists it ──
    assert!(futures::executor::block_on(Plugins.list())
        .expect("empty profile")
        .is_empty());
    let root = base.path().join("config/tauri-explorer/installed-plugins");
    std::fs::create_dir_all(&root).unwrap();
    // The host's package target, as `installed_plugins` derives it.
    let suffix = match std::env::consts::OS {
        "linux" => "unknown-linux-gnu",
        "macos" => "apple-darwin",
        "windows" => "pc-windows-msvc",
        other => other,
    };
    let target = format!("{}-{suffix}", std::env::consts::ARCH);
    std::fs::write(
        root.join("installed.json"),
        json!([{
            "enabled": false,
            "digest": "a".repeat(64),
            "manifest": {
                "formatVersion": 1, "id": "xnmp.trace-explorer", "name": "Trace Explorer",
                "description": "Traces", "version": "1.4.2", "sdkVersion": 2,
                "svelteVersion": "5.56.3", "target": target, "frontend": "index.js",
                "styles": "index.css", "backend": "worker", "contributions": ["trace"],
                "files": {}
            }
        }])
        .to_string(),
    )
    .unwrap();
    let listed = futures::executor::block_on(Plugins.list()).expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Trace Explorer");
    assert_eq!(listed[0].version, "1.4.2");
    assert!(!listed[0].enabled);
}
