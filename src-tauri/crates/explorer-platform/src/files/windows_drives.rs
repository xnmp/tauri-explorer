//! What Windows itself says of drives (#2604): their letters, labels and
//! kinds, the installed WSL distributions, and when a drive comes or goes.
//! No process is started: the list is read again and again while the app is
//! open, and one started while Windows shuts down shows an error.

use std::{
    collections::HashMap,
    mem::size_of,
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Condvar, Mutex, OnceLock, PoisonError,
    },
    time::Duration,
};

use windows::{
    core::{w, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM},
        NetworkManagement::WNet::WNetGetConnectionW,
        Storage::FileSystem::{
            BusTypeUsb, CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
            FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            Diagnostics::Debug::{SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE},
            Ioctl::{
                PropertyStandardQuery, StorageDeviceProperty, IOCTL_STORAGE_QUERY_PROPERTY,
                STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY,
            },
            LibraryLoader::GetModuleHandleW,
            Registry::{
                RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
                KEY_READ, REG_ROUTINE_FLAGS, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
            },
            IO::DeviceIoControl,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
            DBT_DEVICEARRIVAL, DBT_DEVICEREMOVECOMPLETE, MSG, WINDOW_EX_STYLE, WM_DEVICECHANGE,
            WNDCLASSW, WS_OVERLAPPED,
        },
    },
};

/// `GetDriveTypeW`'s kinds, the numbers `Win32_LogicalDisk` uses as well.
pub(super) const REMOVABLE: u32 = 2;
pub(super) const FIXED: u32 = 3;
pub(super) const REMOTE: u32 = 4;

/// How long the list waits for network drives, all together. One that takes
/// longer has what it last had.
const REMOTE_WAIT: Duration = Duration::from_secs(1);

/// A drive that can be opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Volume {
    /// Volume label ("Google Drive", "USB Backup"). May be empty.
    pub label: String,
    /// What a network drive is connected to. Google Drive may show here.
    pub provider: String,
    pub drive_type: u32,
    /// Its disk is on USB: a USB hard drive is [`FIXED`], as an internal one.
    pub usb: bool,
}

fn root(letter: char) -> HSTRING {
    HSTRING::from(format!("{letter}:\\"))
}

/// The drives that can be opened, by letter.
pub(super) fn volumes() -> Vec<(char, Volume)> {
    // SAFETY: takes nothing.
    let mask = unsafe { GetLogicalDrives() };
    let drives: Vec<(char, u32)> = ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        // SAFETY: the path is NUL-terminated and outlives the call.
        .map(|(_, letter)| (letter, unsafe { GetDriveTypeW(&root(letter)) }))
        .collect();
    let of_kind =
        |remote: bool| (drives.iter()).filter(move |(_, kind)| (*kind == REMOTE) == remote);
    // Asked first, they answer while the local ones are read.
    let remote: Vec<char> = of_kind(true).map(|&(letter, _)| letter).collect();
    remotes().ask(&remote);
    let mut found: Vec<(char, Volume)> = of_kind(false)
        .filter_map(|&(letter, kind)| Some((letter, volume(letter, kind)?)))
        .collect();
    found.extend(remotes().answers(&remote, REMOTE_WAIT));
    found.sort_by_key(|(letter, _)| *letter);
    found
}

/// What there is to know of a drive; `None` where it cannot be opened, as a
/// card reader without a card.
fn volume(letter: char, drive_type: u32) -> Option<Volume> {
    let _quiet = Quiet::new();
    let path = root(letter);
    let mut label = [0u16; 261];
    // SAFETY: the path is NUL-terminated, and the buffer has the length told.
    let read = unsafe { GetVolumeInformationW(&path, Some(&mut label), None, None, None, None) };
    if read.is_err() && !std::path::Path::new(&path.to_os_string()).exists() {
        return None;
    }
    Some(Volume {
        label: text(&label),
        provider: match drive_type {
            REMOTE => connection(letter),
            _ => String::new(),
        },
        drive_type,
        usb: drive_type == FIXED && on_usb(letter),
    })
}

/// The text before the first NUL.
fn text(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0);
    String::from_utf16_lossy(&buffer[..end.unwrap_or(buffer.len())])
}

/// Keeps Windows from asking on the screen for a disk that is not there, for
/// what this thread does.
struct Quiet(THREAD_ERROR_MODE);

impl Quiet {
    fn new() -> Self {
        let mut before = THREAD_ERROR_MODE::default();
        // SAFETY: `before` outlives the call.
        let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut before)) };
        Self(before)
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        // SAFETY: sets back what was read.
        let _ = unsafe { SetThreadErrorMode(self.0, None) };
    }
}

fn connection(letter: char) -> String {
    let mut remote = [0u16; 1024];
    let mut length = remote.len() as u32;
    let local = HSTRING::from(format!("{letter}:"));
    // SAFETY: the buffer has the length told, and both outlive the call.
    let read = unsafe { WNetGetConnectionW(&local, Some(PWSTR(remote.as_mut_ptr())), &mut length) };
    match read == ERROR_SUCCESS {
        true => text(&remote),
        false => String::new(),
    }
}

/// Whether the disk of a drive is on the USB bus.
fn on_usb(letter: char) -> bool {
    let device = HSTRING::from(format!("\\\\.\\{letter}:"));
    // No access is asked for: enough for its properties, and needs no rights.
    // SAFETY: the path is NUL-terminated and outlives the call.
    let handle = unsafe {
        CreateFileW(
            &device,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    let Ok(handle) = handle else {
        return false;
    };
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    // What does not fit after the fixed part (the names) is left out.
    let mut device = STORAGE_DEVICE_DESCRIPTOR::default();
    let mut returned = 0;
    // SAFETY: both buffers have the sizes told and, as the count, outlive the
    // call; the handle is open until it is closed below.
    let read = unsafe {
        let read = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(ptr::from_ref(&query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(ptr::from_mut(&mut device).cast()),
            size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32,
            Some(&mut returned),
            None,
        );
        let _ = CloseHandle(handle);
        read
    };
    read.is_ok() && device.BusType == BusTypeUsb
}

// ── Network drives ────────────────────────────────────────────────────────

/// Network drives, each asked on a thread of its own: one whose server is
/// gone can take half a minute to say so.
#[derive(Default)]
struct Remotes {
    drives: Mutex<HashMap<char, Remote>>,
    answered: Condvar,
}

#[derive(Default)]
struct Remote {
    /// Not answered yet. It is not asked again meanwhile, so a drive that
    /// hangs has one thread.
    asked: bool,
    last: Option<Volume>,
}

fn remotes() -> &'static Remotes {
    static REMOTES: OnceLock<Remotes> = OnceLock::new();
    REMOTES.get_or_init(Remotes::default)
}

impl Remotes {
    fn ask(&'static self, letters: &[char]) {
        self.ask_with(letters, |letter| volume(letter, REMOTE), say_changed);
    }

    /// `changed` runs for a drive that says something new: the list may have
    /// gone out without it.
    fn ask_with(&'static self, letters: &[char], read: fn(char) -> Option<Volume>, changed: fn()) {
        let mut drives = self.drives.lock().unwrap_or_else(PoisonError::into_inner);
        drives.retain(|letter, drive| drive.asked || letters.contains(letter));
        for &letter in letters {
            let drive = drives.entry(letter).or_default();
            if drive.asked {
                continue;
            }
            let thread = std::thread::Builder::new().name("network-drive".into());
            let asked = thread.spawn(move || {
                let answer = read(letter);
                let mut drives = self.drives.lock().unwrap_or_else(PoisonError::into_inner);
                let drive = drives.entry(letter).or_default();
                let news = drive.last != answer;
                *drive = Remote {
                    asked: false,
                    last: answer,
                };
                drop(drives);
                self.answered.notify_all();
                if news {
                    changed();
                }
            });
            drive.asked = asked.is_ok();
        }
    }

    /// What `letters` say, or last said where they do not within `wait`.
    fn answers(&self, letters: &[char], wait: Duration) -> Vec<(char, Volume)> {
        let drives = self.drives.lock().unwrap_or_else(PoisonError::into_inner);
        let waiting = |drives: &mut HashMap<char, Remote>| {
            (letters.iter()).any(|letter| drives.get(letter).is_some_and(|d| d.asked))
        };
        let (drives, _) = (self.answered)
            .wait_timeout_while(drives, wait, waiting)
            .unwrap_or_else(PoisonError::into_inner);
        (letters.iter())
            .filter_map(|letter| Some((*letter, drives.get(letter)?.last.clone()?)))
            .collect()
    }
}

// ── WSL ───────────────────────────────────────────────────────────────────

const WSL: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Lxss");

/// The installed WSL distributions, the default one first, as `wsl -l` lists
/// them.
pub(super) fn wsl_distributions() -> Vec<String> {
    distributions_in(WSL)
}

fn distributions_in(key: PCWSTR) -> Vec<String> {
    /// A distribution that is there to use, not one being installed or
    /// removed.
    const INSTALLED: u32 = 1;
    let mut lxss = HKEY::default();
    // SAFETY: the path is a NUL-terminated constant; `lxss` is closed below.
    let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key, None, KEY_READ, &mut lxss) };
    if opened != ERROR_SUCCESS {
        return Vec::new();
    }
    let default = string_value(lxss, PCWSTR::null(), w!("DefaultDistribution"));
    let mut found = Vec::new();
    for index in 0.. {
        let mut id = [0u16; 256];
        let mut length = id.len() as u32;
        // SAFETY: the buffer has the length told and outlives the call.
        let read = unsafe {
            RegEnumKeyExW(
                lxss,
                index,
                Some(PWSTR(id.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if read != ERROR_SUCCESS {
            break;
        }
        let subkey = PCWSTR(id.as_ptr());
        let state = dword_value(lxss, subkey, w!("State"));
        if state.is_some_and(|state| state != INSTALLED) {
            continue;
        }
        if let Some(name) = string_value(lxss, subkey, w!("DistributionName")) {
            let first = default.as_deref() == Some(&text(&id));
            found.push((!first, name));
        }
    }
    // SAFETY: opened above, and not used after.
    let _ = unsafe { RegCloseKey(lxss) };
    found.sort_by_key(|(after, _)| *after);
    found.into_iter().map(|(_, name)| name).collect()
}

fn string_value(key: HKEY, subkey: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut value = [0u16; 512];
    read_value(key, subkey, name, RRF_RT_REG_SZ, &mut value)
        .then(|| text(&value))
        .filter(|value| !value.is_empty())
}

fn dword_value(key: HKEY, subkey: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = [0u32];
    read_value(key, subkey, name, RRF_RT_REG_DWORD, &mut value).then_some(value[0])
}

fn read_value<T>(
    key: HKEY,
    subkey: PCWSTR,
    name: PCWSTR,
    kind: REG_ROUTINE_FLAGS,
    into: &mut [T],
) -> bool {
    let mut size = size_of_val(into) as u32;
    // SAFETY: the names are NUL-terminated, and the buffer, of plain numbers,
    // has the size told; all outlive the call.
    let read = unsafe {
        RegGetValueW(
            key,
            subkey,
            name,
            kind,
            None,
            Some(into.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    read == ERROR_SUCCESS
}

// ── Changes ───────────────────────────────────────────────────────────────

static LIVE: AtomicBool = AtomicBool::new(false);
static CHANGED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

fn say_changed() {
    if let Some(changed) = CHANGED.get() {
        changed();
    }
}
const CLASS: PCWSTR = w!("TauriExplorerDrives");

/// Whether [`watch`] hears of drives.
pub(super) fn updates_live() -> bool {
    LIVE.load(Ordering::Acquire)
}

/// Runs `changed` whenever a drive comes or goes, from a thread of its own,
/// which sleeps meanwhile. Windows tells only windows with no parent, so it
/// has one, never shown. Once per process: a later call changes nothing.
pub(super) fn watch(changed: impl Fn() + Send + Sync + 'static) {
    if CHANGED.set(Box::new(changed)).is_err() {
        return;
    }
    let (ready, started) = mpsc::channel();
    let thread = std::thread::Builder::new().name("drive-changes".into());
    let spawned = thread.spawn(move || {
        let window = open_window();
        LIVE.store(window.is_ok(), Ordering::Release);
        let _ = ready.send(());
        if let Err(error) = window {
            log::warn!("Windows will not say when drives change: {error}");
            return;
        }
        let mut message = MSG::default();
        // SAFETY: `message` outlives each call.
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        }
        LIVE.store(false, Ordering::Release);
    });
    if spawned.is_ok() {
        let _ = started.recv();
    }
}

fn open_window() -> windows::core::Result<HWND> {
    // SAFETY: the class and its name live as long as the process, the
    // procedure is this module's, and the window stays on this thread.
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            PCWSTR::null(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let event = u32::try_from(wparam.0).unwrap_or_default();
    if message == WM_DEVICECHANGE && matches!(event, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE) {
        say_changed();
    }
    // SAFETY: what the window was sent, handed on unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[cfg(test)]
#[path = "../../test_support/windows_drives.rs"]
mod tests;
