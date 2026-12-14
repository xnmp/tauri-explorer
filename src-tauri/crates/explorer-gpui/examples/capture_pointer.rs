//! Capture driver: the shell exactly as the binary starts it, plus a scripted
//! pointer played into its window through GPUI's own input dispatch. It lets
//! a capture on a hidden compositor output show pointer gestures (a marquee
//! band, a tab drag) without moving the user's real cursor.
//!
//! `CAPTURE_POINTER="wait:1500;down:400,600;drag:700,300;wait:500"` with
//! steps `wait:MS`, `move:X,Y` (no button), `down:X,Y[,ctrl]`, `drag:X,Y`
//! (left held, in 8 steps from the last point), `up:X,Y`, `rclick:X,Y` (a
//! right press and release), in logical pixels, plus `key:KEYSTROKE`
//! (GPUI spelling, e.g. `key:ctrl-p`, `key:escape`) and `type:TEXT`, which
//! go through `Window::dispatch_keystroke` (bindings first, then text input).
//! A script holding `;` cannot type it; nothing here needs to.
//! The script ends with the button still held unless it says `up`, so the
//! screenshot shows the gesture in flight.
//!
//! `cargo run --release --example capture_pointer -- [FOLDER]`
//!
//! It runs beside the real app without its single-instance claim, so it
//! never opens the user's `gpui-state.json`: opening migrates and saves
//! the store (the keybinding ledger, a corrupt file set aside). It works on
//! a private copy of the profile's state files in a temp folder instead.

use std::time::Duration;

use explorer_gpui::ui::{self, app_state::AppState, workspace::WorkspaceView};
use gpui_kit::*;

#[derive(Debug, Clone)]
enum Step {
    Wait(u64),
    Move(f32, f32),
    Down(f32, f32, bool),
    Drag(f32, f32),
    Up(f32, f32),
    RightClick(f32, f32),
    Keys(Vec<Keystroke>),
}

/// `Keystroke::parse` wants a `'static` source; a capture script is parsed
/// once per run, so leaking it is fine.
fn keystroke(source: String) -> Option<Keystroke> {
    Keystroke::parse(Box::leak(source.into_boxed_str())).ok()
}

fn parse(script: &str) -> Vec<Step> {
    script
        .split(';')
        .filter_map(|s| {
            let (kind, args) = s.trim().split_once(':')?;
            let n: Vec<&str> = args.split(',').collect();
            let xy = || Some((n.first()?.parse().ok()?, n.get(1)?.parse().ok()?));
            Some(match kind {
                "wait" => Step::Wait(args.parse().ok()?),
                "move" => xy().map(|(x, y)| Step::Move(x, y))?,
                "down" => xy().map(|(x, y)| Step::Down(x, y, n.get(2) == Some(&"ctrl")))?,
                "drag" => xy().map(|(x, y)| Step::Drag(x, y))?,
                "up" => xy().map(|(x, y)| Step::Up(x, y))?,
                "rclick" => xy().map(|(x, y)| Step::RightClick(x, y))?,
                "key" => Step::Keys(vec![keystroke(args.to_string())?]),
                "type" => Step::Keys(
                    args.chars()
                        .map(|c| {
                            let key = if c == ' ' {
                                "space".into()
                            } else {
                                c.to_string()
                            };
                            keystroke(key)
                        })
                        .collect::<Option<_>>()?,
                ),
                _ => return None,
            })
        })
        .collect()
}

/// The profile files `AppState::new` reads beside the store; their copies
/// are the only ones this session may migrate or save.
const PROFILE_FILES: [&str; 4] = [
    "gpui-state.json",
    explorer_gpui::model::store::KEYBINDINGS_VERSION_FILE,
    explorer_gpui::model::keybindings_file::FILE_NAME,
    explorer_gpui::model::settings_file::FILE_NAME,
];

/// Copies the profile's state files into `dir` and returns the copy's
/// store path. A file that is missing or cannot be read is left out.
fn private_store(dir: &std::path::Path) -> std::path::PathBuf {
    let real = explorer_gpui::model::store::Store::default_path();
    for name in PROFILE_FILES {
        if let Some(bytes) = real
            .as_deref()
            .and_then(|p| std::fs::read(p.with_file_name(name)).ok())
        {
            if let Err(e) = std::fs::write(dir.join(name), bytes) {
                eprintln!("capture_pointer: cannot copy {name}: {e}");
            }
        }
    }
    dir.join(PROFILE_FILES[0])
}

fn main() {
    let start = explorer_gpui::model::launch::start_path(std::env::args().skip(1));
    let profile = tempfile::Builder::new()
        .prefix("capture-pointer-")
        .tempdir()
        .expect("private profile folder");
    let store_path = private_store(profile.path());
    let steps = parse(&std::env::var("CAPTURE_POINTER").unwrap_or_default());
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            let state = AppState::new(Some(store_path.clone()));
            let start = start.unwrap_or_else(|| state.home.clone());
            explorer_gpui::model::platform::install();
            ui::init(state, cx);
            ui::drives::start(cx);
            let opts = ui::window_options(cx);
            let handle = gpui_kit::open_window(opts, cx, move |window, cx| {
                cx.new(|cx| WorkspaceView::new(start, window, cx))
            })
            .expect("window");
            cx.activate(true);
            let (handle, _workspace) = handle;
            cx.spawn(async move |cx| {
                let mut at = point(px(0.), px(0.));
                for step in steps {
                    let events: Vec<PlatformInput> = match step {
                        Step::Keys(keys) => {
                            for key in keys {
                                let _ = cx.update_window(handle, |_, window, cx| {
                                    window.dispatch_keystroke(key, cx);
                                });
                                cx.background_executor()
                                    .timer(Duration::from_millis(30))
                                    .await;
                            }
                            continue;
                        }
                        Step::Wait(ms) => {
                            cx.background_executor()
                                .timer(Duration::from_millis(ms))
                                .await;
                            continue;
                        }
                        Step::Move(x, y) => {
                            at = point(px(x), px(y));
                            vec![MouseMoveEvent {
                                position: at,
                                pressed_button: None,
                                modifiers: Modifiers::default(),
                            }
                            .to_platform_input()]
                        }
                        Step::Down(x, y, ctrl) => {
                            at = point(px(x), px(y));
                            vec![MouseDownEvent {
                                button: MouseButton::Left,
                                position: at,
                                modifiers: Modifiers {
                                    control: ctrl,
                                    ..Default::default()
                                },
                                click_count: 1,
                                first_mouse: false,
                            }
                            .to_platform_input()]
                        }
                        Step::Drag(x, y) => {
                            let from = at;
                            at = point(px(x), px(y));
                            (1..=8)
                                .map(|i| {
                                    let f = i as f32 / 8.0;
                                    MouseMoveEvent {
                                        position: point(
                                            from.x + (at.x - from.x) * f,
                                            from.y + (at.y - from.y) * f,
                                        ),
                                        pressed_button: Some(MouseButton::Left),
                                        modifiers: Modifiers::default(),
                                    }
                                    .to_platform_input()
                                })
                                .collect()
                        }
                        Step::RightClick(x, y) => {
                            at = point(px(x), px(y));
                            vec![
                                MouseDownEvent {
                                    button: MouseButton::Right,
                                    position: at,
                                    modifiers: Modifiers::default(),
                                    click_count: 1,
                                    first_mouse: false,
                                }
                                .to_platform_input(),
                                MouseUpEvent {
                                    button: MouseButton::Right,
                                    position: at,
                                    modifiers: Modifiers::default(),
                                    click_count: 1,
                                }
                                .to_platform_input(),
                            ]
                        }
                        Step::Up(x, y) => {
                            at = point(px(x), px(y));
                            vec![MouseUpEvent {
                                button: MouseButton::Left,
                                position: at,
                                modifiers: Modifiers::default(),
                                click_count: 1,
                            }
                            .to_platform_input()]
                        }
                    };
                    for event in events {
                        let _ = cx.update_window(handle, |_, window, cx| {
                            window.dispatch_event(event, cx);
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                    }
                }
            })
            .detach();
        });
}
