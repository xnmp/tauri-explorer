//! Runs `tauri-explorer --file-dialog` for one request, while the calling
//! thread keeps handling its windows' messages as it would for any dialog.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HMODULE, HWND, WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, DispatchMessageW, GetAncestor, MsgWaitForMultipleObjectsEx,
    PeekMessageW, PostQuitMessage, SetForegroundWindow, TranslateMessage, GA_ROOT, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_QUIT,
};

use crate::protocol::{Reply, Request, FLAG, READY};

/// How long the picker's window may take to open.
const PATIENCE: Duration = Duration::from_secs(15);

/// Tauri Explorer's path, from the file beside this DLL.
fn app() -> Option<PathBuf> {
    let mut module = HMODULE::default();
    let mut path = [0u16; 1024];
    // SAFETY: the address is this module's, and the buffer outlives the call.
    let length = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(app as *const () as *const u16),
            &mut module,
        )
        .ok()?;
        GetModuleFileNameW(Some(module), &mut path) as usize
    };
    let dll = PathBuf::from(std::ffi::OsString::from_wide(path.get(..length)?));
    let app = std::fs::read_to_string(dll.with_file_name("app.txt")).ok()?;
    Some(PathBuf::from(app.trim())).filter(|app| app.is_file())
}

fn start(request: &Request) -> Option<Child> {
    let app = app()?;
    let mut child = Command::new(&app)
        .arg(FLAG)
        .current_dir(app.parent()?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let sent = serde_json::to_string(request).ok().and_then(|line| {
        // Dropping stdin ends the request.
        writeln!(child.stdin.take()?, "{line}").ok()
    });
    if sent.is_none() {
        let _ = child.kill();
        return None;
    }
    Some(child)
}

/// The owner cannot be used while its dialog is open.
struct Modal(Option<HWND>);

impl Modal {
    fn new(owner: HWND) -> Self {
        // SAFETY: these take any handle; a stale one does nothing.
        unsafe {
            let root = GetAncestor(owner, GA_ROOT);
            let modal = !root.is_invalid() && IsWindowEnabled(root).as_bool();
            Self(modal.then(|| {
                let _ = EnableWindow(root, false);
                root
            }))
        }
    }
}

impl Drop for Modal {
    fn drop(&mut self) {
        if let Some(owner) = self.0 {
            // SAFETY: as in `new`.
            unsafe {
                let _ = EnableWindow(owner, true);
                let _ = SetForegroundWindow(owner);
            }
        }
    }
}

/// Shows the picker and waits for its answer; `None` when it could not be
/// shown or did not answer. `closed` ends the wait as a cancel.
pub fn run(owner: HWND, request: &Request, closed: &dyn Fn() -> bool) -> Option<Reply> {
    let _modal = Modal::new(owner);
    let mut child = start(request)?;
    // SAFETY: lets the picker take the foreground this program has.
    let _ = unsafe { AllowSetForegroundWindow(child.id()) };
    let ready = Arc::new(AtomicBool::new(false));
    let output = child.stdout.take()?;
    let reader = std::thread::Builder::new().spawn({
        let ready = ready.clone();
        move || {
            let mut lines = BufReader::new(output).lines().map_while(Result::ok);
            if lines.next()? != READY {
                return None;
            }
            ready.store(true, Ordering::Release);
            serde_json::from_str::<Reply>(&lines.next()?).ok()
        }
    });
    let Ok(reader) = reader else {
        let _ = child.kill();
        return None;
    };
    let deadline = Instant::now() + PATIENCE;
    let cancelled = loop {
        let wait = if ready.load(Ordering::Acquire) {
            INFINITE
        } else {
            match deadline.checked_duration_since(Instant::now()) {
                Some(left) => left.as_millis() as u32 + 1,
                None => break false,
            }
        };
        // SAFETY: the thread's handle lives until it is joined below.
        let woken = unsafe {
            MsgWaitForMultipleObjectsEx(
                Some(&[HANDLE(reader.as_raw_handle())]),
                wait,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if woken == WAIT_OBJECT_0 {
            return reader.join().ok().flatten();
        }
        if woken == WAIT_FAILED {
            break false;
        }
        if !handle_messages() || closed() {
            break true;
        }
    };
    let _ = child.kill();
    cancelled.then(Reply::default)
}

/// Handles the thread's waiting messages; false once it is asked to quit.
fn handle_messages() -> bool {
    let mut message = MSG::default();
    // SAFETY: an ordinary message loop on the calling thread.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            if message.message == WM_QUIT {
                PostQuitMessage(message.wParam.0 as i32);
                return false;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    true
}
