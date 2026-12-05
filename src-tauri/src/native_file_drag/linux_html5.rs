//! WebKit owns the GTK source. Observe that widget's context lifetime without
//! starting a second drag; native and renderer completion share one sink.
use gtk::{glib::SignalHandlerId, prelude::*};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

#[derive(Debug)]
pub(super) enum Outcome {
    Completed(drag::DragResult),
    /// WebKitGTK's drag source omitted `text/uri-list` from `context.list_targets()`,
    /// so Wry cannot receive native `Enter`/`Drop`; return authority to DOM drop (#2020).
    FallbackToDom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ObserveError {
    AlreadyEnded,
    MissingUriList,
}

impl ObserveError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::AlreadyEnded => "HTML5 native source already ended",
            Self::MissingUriList => "WebKitGTK drag source omitted text/uri-list",
        }
    }
}

type Completion = Box<dyn FnOnce(Outcome)>;
struct Callbacks {
    bind: Option<Box<dyn FnOnce(super::NativeContext)>>,
    complete: Completion,
}
const CONTEXT_HISTORY: usize = 8;
const FILE_DRAG_URI_PREFIX: &str = "urn:tauri-explorer:file-drag:";
static NEXT_CONTEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

type StagedPaths = VecDeque<(String, Vec<PathBuf>)>;

// Validated paths staged by `adopt_html5_file_drag` before `with_webview` runs
// on the GTK main thread, so an early `drag-data-get(text/uri-list)` can export
// verified `file://` URIs without racing Tokio→GTK dispatch (#2020).
fn staged_store() -> &'static Mutex<StagedPaths> {
    static STAGED: OnceLock<Mutex<StagedPaths>> = OnceLock::new();
    STAGED.get_or_init(|| Mutex::new(VecDeque::new()))
}

pub(super) fn stage_paths(session: &str, paths: Vec<PathBuf>) {
    let mut staged = staged_store()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    staged.retain(|(id, _)| id != session);
    staged.push_back((session.to_owned(), paths));
    while staged.len() > CONTEXT_HISTORY {
        staged.pop_front();
    }
}

pub(super) fn unstage_paths(session: &str) {
    let mut staged = staged_store()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    staged.retain(|(id, _)| id != session);
}

fn staged_paths(session: &str) -> Option<Vec<PathBuf>> {
    let staged = staged_store()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    staged
        .iter()
        .rev()
        .find(|(id, _)| id == session)
        .map(|(_, paths)| paths.clone())
}

struct Context {
    // Keep the source context alive only during its native gesture. Retaining
    // an ended context also retains GTK's cancellation icon, which can remain
    // mapped over the source row and intercept the next gesture's input.
    live_context: Option<gtk::gdk::DragContext>,
    _window: gtk::gdk::Window,
    id: usize,
    token: usize,
    window: usize,
    session: Option<String>,
    /// False only when `context.list_targets()` was non-empty and lacked `text/uri-list`.
    has_uri_list: bool,
    ended: bool,
}
struct Source<T> {
    session: String,
    context: Option<usize>,
    completion: T,
    paths: Vec<PathBuf>,
}
#[derive(Default)]
struct Lifecycle<T> {
    source: Option<Source<T>>,
}
impl<T> Lifecycle<T> {
    fn adopt(&mut self, session: &str, paths: Vec<PathBuf>, completion: T) -> Option<T> {
        self.source
            .replace(Source {
                session: session.into(),
                context: None,
                completion,
                paths,
            })
            .map(|source| source.completion)
    }
    fn bind(&mut self, session: &str, context: usize) -> Option<&mut T> {
        if let Some(source) = self.source.as_mut().filter(|source| {
            source.session == session
                && (source.context.is_none() || source.context == Some(context))
        }) {
            source.context = Some(context);
            return Some(&mut source.completion);
        }
        None
    }
    fn end_context(&mut self, context: usize) -> Option<T> {
        if self
            .source
            .as_ref()
            .is_some_and(|source| source.context == Some(context))
        {
            self.source.take().map(|source| source.completion)
        } else {
            None
        }
    }
    fn end_session(&mut self, session: &str) -> Option<T> {
        if self
            .source
            .as_ref()
            .is_some_and(|source| source.session == session)
        {
            self.source.take().map(|source| source.completion)
        } else {
            None
        }
    }
    fn native_active(&self, session: &str) -> bool {
        self.source
            .as_ref()
            .is_some_and(|source| source.session == session && source.context.is_some())
    }
    fn take_unbound(&mut self) -> Option<(String, T)> {
        if self
            .source
            .as_ref()
            .is_some_and(|source| source.context.is_none())
        {
            self.source
                .take()
                .map(|source| (source.session, source.completion))
        } else {
            None
        }
    }
}

/// Only treat `text/uri-list` as missing when GTK advertised a non-empty target
/// list without it (e.g. WebKitGTK stripping `text/uri-list` on web drags, #2020).
fn targets_support_uri_list<'a>(targets: impl IntoIterator<Item = &'a str>) -> bool {
    let mut saw_any = false;
    for target in targets {
        saw_any = true;
        if target == "text/uri-list" {
            return true;
        }
    }
    !saw_any
}
struct Tracker {
    view: gtk::glib::WeakRef<webkit2gtk::WebView>,
    handlers: Vec<SignalHandlerId>,
    lifecycle: Lifecycle<Callbacks>,
    contexts: VecDeque<Context>,
}
thread_local! {
    static VIEWS: RefCell<HashMap<String, Tracker>> = RefCell::new(HashMap::new());
}

pub(super) fn watch(owner: &str, view: &webkit2gtk::WebView) {
    let same_view = VIEWS.with(|views| {
        views
            .borrow()
            .get(owner)
            .is_some_and(|tracker| tracker.view.upgrade().as_ref() == Some(view))
    });
    if same_view {
        return;
    }
    destroy(owner);
    let mut handlers = Vec::new();
    {
        let owner = owner.to_owned();
        handlers.push(view.connect_drag_begin(move |_, context| {
            let id = context.as_ptr() as usize;
            let window = source_window(context);
            let token = NEXT_CONTEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // Only mark missing when GTK reported a non-empty source target list
            // that lacks `text/uri-list` (e.g. WebKitGTK dropping `text/uri-list`
            // from web-authored drags, #2020).
            let target_names: Vec<_> = context
                .list_targets()
                .into_iter()
                .map(|atom| atom.name())
                .collect();
            let has_uri_list =
                targets_support_uri_list(target_names.iter().map(|name| name.as_str()));
            let fallback = VIEWS.with(|views| {
                let mut views = views.borrow_mut();
                let tracker = views.get_mut(&owner)?;
                tracker.contexts.retain(|old| old.id != id);
                tracker.contexts.push_back(Context {
                    live_context: Some(context.clone()),
                    _window: context.source_window(),
                    id,
                    token,
                    window,
                    session: None,
                    has_uri_list,
                    ended: false,
                });
                while tracker.contexts.len() > CONTEXT_HISTORY {
                    tracker.contexts.pop_front();
                }
                if !has_uri_list {
                    tracker.lifecycle.take_unbound()
                } else {
                    None
                }
            });
            if let Some((session, completion)) = fallback {
                log::warn!("WebKitGTK drag-begin omitted text/uri-list; falling back to DOM drop");
                unstage_paths(&session);
                (completion.complete)(Outcome::FallbackToDom);
            }
        }));
    }
    {
        let owner = owner.to_owned();
        // WebKit's default class handler populates SelectionData. The AFTER
        // handler sees its immutable source HTML, never receiver-provided HTML.
        handlers.push(view.connect_local("drag-data-get", true, move |values| {
            let context = values[1]
                .get::<gtk::gdk::DragContext>()
                .expect("GTK drag context");
            let data = values[2]
                .get::<&gtk::SelectionData>()
                .expect("GTK selection data");
            source_data(&owner, context.as_ptr() as usize, data);
            None
        }));
    }
    {
        let owner = owner.to_owned();
        handlers.push(view.connect_drag_end(move |_, context| {
            end_context(&owner, context.as_ptr() as usize, drag::DragResult::Dropped);
        }));
    }
    {
        let owner = owner.to_owned();
        handlers.push(view.connect_drag_failed(move |_, context, _| {
            end_context(&owner, context.as_ptr() as usize, drag::DragResult::Cancel);
            gtk::glib::Propagation::Proceed
        }));
    }
    {
        let owner = owner.to_owned();
        handlers.push(view.connect_destroy(move |_| destroy(&owner)));
    }
    VIEWS.with(|views| {
        views.borrow_mut().insert(
            owner.to_owned(),
            Tracker {
                view: view.downgrade(),
                handlers,
                lifecycle: Lifecycle { source: None },
                contexts: VecDeque::new(),
            },
        )
    });
}
fn end_context(owner: &str, context: usize, result: drag::DragResult) {
    let retired = VIEWS.with(|views| {
        views.borrow_mut().get_mut(owner).map(|tracker| {
            let mut ended_session = None;
            let retired_context = tracker
                .contexts
                .iter_mut()
                .find(|observed| observed.id == context)
                .and_then(|observed| {
                    observed.ended = true;
                    ended_session = observed.session.clone();
                    observed.live_context.take()
                });
            (
                tracker.lifecycle.end_context(context),
                retired_context,
                ended_session,
            )
        })
    });
    if let Some((completion, retired_context, ended_session)) = retired {
        // Release native UI resources outside the tracker borrow. Immutable
        // session/token history and the IPC-window pin remain available for
        // delayed source correlation; receiver tokens never reuse addresses.
        drop(retired_context);
        if let Some(session) = ended_session {
            unstage_paths(&session);
        }
        if let Some(completion) = completion {
            (completion.complete)(Outcome::Completed(result));
        }
    }
}

fn destroy(owner: &str) {
    let tracker = VIEWS.with(|views| views.borrow_mut().remove(owner));
    if let Some(mut tracker) = tracker {
        if let Some(view) = tracker.view.upgrade() {
            for handler in tracker.handlers {
                view.disconnect(handler);
            }
        }
        if let Some(source) = tracker.lifecycle.source.take() {
            unstage_paths(&source.session);
            (source.completion.complete)(Outcome::Completed(drag::DragResult::Cancel));
        }
    }
}
fn source_window(context: &gtk::gdk::DragContext) -> usize {
    // SAFETY: GTK supplies a live source context during this signal.
    unsafe { gtk::gdk::ffi::gdk_drag_context_get_source_window(context.as_ptr()) as usize }
}
fn token_for_window(
    contexts: impl Iterator<Item = (usize, usize)>,
    window: usize,
) -> Option<usize> {
    contexts
        .filter(|(candidate, _)| *candidate == window)
        .map(|(_, token)| token)
        .max()
}
pub(super) fn context_for_window(window: usize) -> Option<usize> {
    VIEWS.with(|views| {
        token_for_window(
            views.borrow().values().flat_map(|tracker| {
                tracker
                    .contexts
                    .iter()
                    .map(|context| (context.window, context.token))
            }),
            window,
        )
    })
}

pub(super) fn native_active(owner: &str, session: &str) -> bool {
    VIEWS.with(|views| {
        views
            .borrow()
            .get(owner)
            .is_some_and(|tracker| tracker.lifecycle.native_active(session))
    })
}
pub(super) fn finish(owner: &str, session: &str) {
    unstage_paths(session);
    let completion = VIEWS.with(|views| {
        views
            .borrow_mut()
            .get_mut(owner)
            .and_then(|tracker| tracker.lifecycle.end_session(session))
    });
    if let Some(completion) = completion {
        (completion.complete)(Outcome::Completed(drag::DragResult::Cancel));
    }
}
pub(super) fn observe(
    owner: &str,
    session: &str,
    paths: Vec<PathBuf>,
    view: &webkit2gtk::WebView,
    bind: impl FnOnce(super::NativeContext) + 'static,
    complete: impl FnOnce(Outcome) + 'static,
) -> Result<(), ObserveError> {
    watch(owner, view);
    let old = VIEWS.with(|views| {
        let mut views = views.borrow_mut();
        let tracker = views.get_mut(owner).unwrap();
        let known = tracker
            .contexts
            .iter()
            .rev()
            .find(|context| context.session.as_deref() == Some(session));
        if known.is_some_and(|context| context.ended) {
            return Err(ObserveError::AlreadyEnded);
        }
        let live_missing_uri_list = known.is_none()
            && tracker
                .contexts
                .iter()
                .rev()
                .find(|context| !context.ended)
                .is_some_and(|context| context.session.is_none() && !context.has_uri_list);
        if known.is_some_and(|context| !context.has_uri_list) || live_missing_uri_list {
            log::warn!("WebKitGTK drag source omitted text/uri-list; falling back to DOM drop");
            return Err(ObserveError::MissingUriList);
        }
        let context = known.map(|context| (context.id, context.token));
        let old = tracker.lifecycle.adopt(
            session,
            paths,
            Callbacks {
                bind: Some(Box::new(bind)),
                complete: Box::new(complete),
            },
        );
        let bound = context.and_then(|(context, window)| {
            tracker
                .lifecycle
                .bind(session, context)
                .and_then(|callbacks| callbacks.bind.take())
                .map(|bind| (bind, window))
        });
        Ok((old, bound))
    })?;
    if let Some(old) = old.0 {
        (old.complete)(Outcome::Completed(drag::DragResult::Cancel));
    }
    if let Some((bind, context)) = old.1 {
        bind(context);
    }
    Ok(())
}

fn valid_session_token(session: &str) -> bool {
    !session.is_empty()
        && session.len() <= 128
        && session
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

fn source_session(html: &[u8]) -> Option<String> {
    let html = std::str::from_utf8(html).ok()?;
    let (_, tail) = html.split_once("urn:tauri-explorer:drag:")?;
    let session = tail
        .split(|ch: char| ch == '<' || ch.is_whitespace())
        .next()?;
    valid_session_token(session).then(|| session.to_owned())
}

/// Extract the session ID from our Linux filesystem `text/uri-list` carrier
/// (`urn:tauri-explorer:file-drag:<session>`, #2020). Rejects multi-URI lists
/// or malformed payloads so arbitrary text is never mistaken for our carrier.
fn file_drag_carrier_session(raw: &[u8]) -> Option<String> {
    let body = raw.split(|&b| b == 0).next()?;
    let text = std::str::from_utf8(body).ok()?;
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let line = lines.next()?;
    if lines.next().is_some() {
        return None;
    }
    let session = line.strip_prefix(FILE_DRAG_URI_PREFIX)?;
    valid_session_token(session).then(|| session.to_owned())
}

/// Match `_NETSCAPE_URL` (`<uri>\n<title>`) carrying our internal file-drag URN.
fn netscape_url_carrier_session(raw: &[u8]) -> Option<String> {
    let body = raw.split(|&b| b == 0).next()?;
    let text = std::str::from_utf8(body).ok()?;
    let first = text.lines().next()?.trim();
    let session = first.strip_prefix(FILE_DRAG_URI_PREFIX)?;
    valid_session_token(session).then(|| session.to_owned())
}

/// The HTML flavour exists only to carry the session marker to this process,
/// yet GTK offers it to every receiver. HTML-first receivers (Obsidian, rich
/// text editors) would paste the private URN instead of importing the dropped
/// files, so each receiver gets an empty fragment, which they treat as absent
/// (#1656). The app's own DOM drop targets read the marker only through
/// WebKit's same-origin custom pasteboard copy, never this flavour, and native
/// routing uses the session bound here.
fn consume_source_html(html: &[u8]) -> Option<(String, &'static [u8])> {
    source_session(html).map(|session| (session, &b""[..]))
}

fn bind_context_session(owner: &str, context: usize, session: &str) {
    let outcome = VIEWS.with(|views| {
        views.borrow_mut().get_mut(owner).and_then(|tracker| {
            let observed = tracker
                .contexts
                .iter_mut()
                .find(|observed| observed.id == context)?;
            observed.session = Some(session.to_owned());
            let token = observed.token;
            if observed.ended {
                return tracker.lifecycle.end_session(session).map(|completion| {
                    (
                        None,
                        Some((completion, Outcome::Completed(drag::DragResult::Cancel))),
                    )
                });
            }
            if !observed.has_uri_list {
                return tracker
                    .lifecycle
                    .end_session(session)
                    .map(|completion| (None, Some((completion, Outcome::FallbackToDom))));
            }
            tracker
                .lifecycle
                .bind(session, context)
                .and_then(|callbacks| callbacks.bind.take())
                .map(|bind| (Some((bind, token)), None))
        })
    });
    if let Some((bind, complete)) = outcome {
        if let Some((bind, token)) = bind {
            bind(token);
        }
        if let Some((complete, result)) = complete {
            unstage_paths(session);
            (complete.complete)(result);
        }
    }
}

fn source_data(owner: &str, context: usize, data: &gtk::SelectionData) {
    let target = data.target().name();
    if target == "text/html" && (1..=64 * 1024).contains(&data.length()) {
        if let Some((session, exported)) = consume_source_html(&data.data()) {
            data.set(&data.target(), 8, exported);
            bind_context_session(owner, context, &session);
        }
    } else if target == "text/uri-list" {
        let carrier = (1..=64 * 1024)
            .contains(&data.length())
            .then(|| file_drag_carrier_session(&data.data()))
            .flatten();
        if let Some(session) = carrier.as_deref() {
            bind_context_session(owner, context, session);
        }
        let (paths, context_ended) = VIEWS.with(|views| {
            views
                .borrow()
                .get(owner)
                .map(|tracker| {
                    let observed = tracker
                        .contexts
                        .iter()
                        .find(|observed| observed.id == context);
                    let ended = observed.is_some_and(|observed| observed.ended);
                    let adopted = tracker
                        .lifecycle
                        .source
                        .as_ref()
                        .filter(|source| {
                            source.context == Some(context)
                                && observed.is_some_and(|observed| {
                                    observed.session.as_deref() == Some(source.session.as_str())
                                })
                        })
                        .map(|source| source.paths.clone());
                    (adopted, ended)
                })
                .unwrap_or((None, false))
        });
        let paths = paths.or_else(|| {
            (!context_ended)
                .then_some(carrier.as_deref())
                .flatten()
                .and_then(staged_paths)
        });
        if let Some(paths) = paths {
            // WebKitGTK 2.52 collapsed multi-URI DOM strings into one URL, and
            // WebKitGTK 2.54.4+ omits `text/uri-list` altogether for `file://`
            // DOM payloads (#2020). Export every verified file URI through GTK.
            let uris: Vec<String> = paths
                .iter()
                .filter_map(|path| {
                    gtk::glib::filename_to_uri(path, None)
                        .ok()
                        .map(|uri| uri.to_string())
                })
                .collect();
            if uris.len() == paths.len() {
                data.set_uris(&uris.iter().map(String::as_str).collect::<Vec<_>>());
                return;
            }
        }
        // Never leak the internal carrier URN to external drop receivers.
        if carrier.is_some() {
            data.set(&data.target(), 8, &[]);
        }
    } else if target == "_NETSCAPE_URL"
        && (1..=64 * 1024).contains(&data.length())
        && netscape_url_carrier_session(&data.data()).is_some()
    {
        data.set(&data.target(), 8, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        consume_source_html, file_drag_carrier_session, netscape_url_carrier_session,
        source_session, stage_paths, staged_paths, targets_support_uri_list, token_for_window,
        unstage_paths, Lifecycle, CONTEXT_HISTORY,
    };
    use std::path::PathBuf;
    #[test]
    fn pooled_ipc_window_uses_newest_context_across_all_source_owners() {
        assert_eq!(
            token_for_window([(77, 3), (88, 9), (77, 1), (77, 7)].into_iter(), 77),
            Some(7)
        );
        assert_eq!(token_for_window([(77, 3)].into_iter(), 88), None);
    }
    #[test]
    fn source_marker_accepts_webkit_html_but_not_unbounded_or_malformed_identity() {
        assert_eq!(
            source_session(br#"<span style="color: black">urn:tauri-explorer:drag:abc-123</span>"#),
            Some("abc-123".into())
        );
        for html in [
            b"urn:tauri-explorer:drag:".as_slice(),
            b"urn:tauri-explorer:drag:abc/def",
            b"plain text",
            &[0xff],
        ] {
            assert_eq!(source_session(html), None);
        }
        assert_eq!(
            source_session(format!("urn:tauri-explorer:drag:{}", "x".repeat(129)).as_bytes()),
            None
        );
    }
    #[test]
    fn session_marker_is_read_but_never_exported_to_receivers() {
        let (session, exported) = consume_source_html(
            br#"<span style="color: black">urn:tauri-explorer:drag:abc-123</span>"#,
        )
        .expect("WebKit-serialized carrier");
        assert_eq!(session, "abc-123");
        assert!(exported.is_empty(), "receivers must not see the URN");
        // HTML that is not a valid carrier is left as WebKit produced it.
        assert_eq!(consume_source_html(b"<b>notes</b>"), None);
        assert_eq!(consume_source_html(b"urn:tauri-explorer:drag:a/b"), None);
    }
    #[test]
    fn old_context_and_old_renderer_completion_cannot_retire_replacement() {
        let mut lifecycle = Lifecycle { source: None };
        assert_eq!(lifecycle.adopt("a", vec![], "complete-a"), None);
        lifecycle.bind("a", 10);
        assert_eq!(
            lifecycle.adopt("b", vec![], "complete-b"),
            Some("complete-a")
        );
        lifecycle.bind("b", 20);
        assert_eq!(lifecycle.end_context(10), None);
        assert_eq!(lifecycle.end_session("a"), None);
        assert!(lifecycle.native_active("b"));
        assert_eq!(lifecycle.end_context(20), Some("complete-b"));
        assert_eq!(lifecycle.end_session("b"), None);
    }
    #[test]
    fn unmarked_old_context_cannot_bind_or_complete_a_pending_successor() {
        let mut lifecycle = Lifecycle { source: None };
        lifecycle.adopt("a", vec![], "complete-a");
        assert_eq!(
            lifecycle.adopt("b", vec![], "complete-b"),
            Some("complete-a")
        );
        assert_eq!(lifecycle.end_context(10), None);
        assert_eq!(lifecycle.bind("a", 10), None);
        assert_eq!(lifecycle.bind("b", 20), Some(&mut "complete-b"));
        assert_eq!(lifecycle.end_context(10), None);
        assert_eq!(lifecycle.end_context(20), Some("complete-b"));
    }
    #[test]
    fn late_adoption_awaits_exact_html_identity_instead_of_guessing_a_context() {
        let mut lifecycle = Lifecycle { source: None };
        lifecycle.adopt("late", vec![], "complete-late");
        assert_eq!(lifecycle.end_context(10), None);
        assert!(!lifecycle.native_active("late"));
        assert_eq!(lifecycle.bind("other", 10), None);
        assert_eq!(lifecycle.bind("late", 20), Some(&mut "complete-late"));
        assert!(lifecycle.native_active("late"));
        assert_eq!(lifecycle.end_session("late"), Some("complete-late"));
    }
    #[test]
    fn file_drag_carrier_accepts_only_single_valid_session_urn() {
        assert_eq!(
            file_drag_carrier_session(b"urn:tauri-explorer:file-drag:abc-123\r\n"),
            Some("abc-123".into())
        );
        assert_eq!(
            file_drag_carrier_session(
                b"# comment\r\nurn:tauri-explorer:file-drag:abc-123\0trailing"
            ),
            Some("abc-123".into())
        );
        for raw in [
            b"urn:tauri-explorer:file-drag:".as_slice(),
            b"urn:tauri-explorer:file-drag:abc/def",
            b"urn:tauri-explorer:drag:abc-123",
            b"file:///tmp/a.txt",
            b"urn:tauri-explorer:file-drag:a\r\nfile:///tmp/a.txt",
            b"urn:tauri-explorer:file-drag:a\r\nurn:tauri-explorer:file-drag:b",
            &[0xff],
        ] {
            assert_eq!(file_drag_carrier_session(raw), None);
        }
        assert_eq!(
            file_drag_carrier_session(
                format!("urn:tauri-explorer:file-drag:{}", "x".repeat(129)).as_bytes()
            ),
            None
        );
    }
    #[test]
    fn netscape_url_carrier_matches_internal_urn_only() {
        assert_eq!(
            netscape_url_carrier_session(b"urn:tauri-explorer:file-drag:sess-9\nTitle\0"),
            Some("sess-9".into())
        );
        assert_eq!(
            netscape_url_carrier_session(b"https://example.com\nExample"),
            None
        );
        assert_eq!(
            netscape_url_carrier_session(b"urn:tauri-explorer:drag:sess-9\nRecent"),
            None
        );
    }
    #[test]
    fn targets_support_uri_list_detects_webkitgtk_stripping_without_false_positives() {
        assert!(targets_support_uri_list([]));
        assert!(targets_support_uri_list(["text/html", "text/uri-list"]));
        assert!(!targets_support_uri_list([
            "text/html",
            "org.webkitgtk.WebKit.custom-pasteboard-data",
        ]));
    }
    #[test]
    fn take_unbound_falls_back_only_before_context_binds() {
        let mut lifecycle = Lifecycle { source: None };
        lifecycle.adopt("s1", vec![], "fallback-1");
        assert_eq!(lifecycle.take_unbound(), Some(("s1".into(), "fallback-1")));
        assert_eq!(lifecycle.take_unbound(), None);

        lifecycle.adopt("s2", vec![], "bound-2");
        lifecycle.bind("s2", 42);
        assert_eq!(lifecycle.take_unbound(), None);
        assert_eq!(lifecycle.end_context(42), Some("bound-2"));
    }
    #[test]
    fn staged_paths_are_bounded_and_cleaned_up() {
        let prefix = "test-stage-bound-";
        for idx in 0..(CONTEXT_HISTORY + 3) {
            stage_paths(
                &format!("{prefix}{idx}"),
                vec![PathBuf::from(format!("/tmp/{idx}.txt"))],
            );
        }
        assert_eq!(staged_paths(&format!("{prefix}0")), None);
        let newest = format!("{prefix}{}", CONTEXT_HISTORY + 2);
        assert_eq!(
            staged_paths(&newest),
            Some(vec![PathBuf::from(format!(
                "/tmp/{}.txt",
                CONTEXT_HISTORY + 2
            ))])
        );
        unstage_paths(&newest);
        assert_eq!(staged_paths(&newest), None);
    }
}
