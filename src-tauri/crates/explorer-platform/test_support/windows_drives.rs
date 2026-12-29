use super::*;
use crate::process_ext::NoConsole as _;
use std::{process::Command, sync::atomic::AtomicUsize, time::Instant};
use windows::Win32::{
    Storage::FileSystem::{DefineDosDeviceW, DDD_EXACT_MATCH_ON_REMOVE, DDD_REMOVE_DEFINITION},
    System::Registry::{RegDeleteTreeW, RegSetKeyValueW, REG_DWORD, REG_SZ, REG_VALUE_TYPE},
};

/// Held by the tests that list the machine's drives: one adds to them.
static DRIVES: Mutex<()> = Mutex::new(());

/// What PowerShell says of the drives, as the list was read before (#2604).
fn as_powershell_says() -> Vec<(char, Volume)> {
    let script = "$bus = @{}; \
         Get-Partition | Where-Object DriveLetter | ForEach-Object { \
             try { $bus[\"$($_.DriveLetter):\"] = (Get-Disk -Number $_.DiskNumber).BusType } catch {} }; \
         Get-CimInstance Win32_LogicalDisk | ForEach-Object { \
             \"$($_.DeviceID)|$($_.VolumeName)|$($_.ProviderName)|$($_.DriveType)|$($bus[$_.DeviceID])\" }";
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .no_console()
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (text.lines())
        .map(|line| {
            let fields: Vec<&str> = line.trim().split('|').collect();
            let volume = Volume {
                label: fields[1].into(),
                provider: fields[2].into(),
                drive_type: fields[3].parse().unwrap(),
                usb: fields[4].eq_ignore_ascii_case("USB"),
            };
            (fields[0].chars().next().unwrap(), volume)
        })
        .collect()
}

#[test]
fn drives_are_what_powershell_says_they_are() {
    let _alone = DRIVES.lock();
    let mut told = as_powershell_says();
    // A drive with nothing in it is left out, as before.
    told.retain(|(letter, _)| std::path::Path::new(&format!("{letter}:\\")).exists());
    let own = volumes();
    assert!(own.iter().any(|(letter, _)| *letter == 'C'), "{own:?}");
    assert_eq!(own, told);
}

/// A drive letter for a folder, gone when dropped.
struct Letter(char, HSTRING);

impl Letter {
    fn new(folder: &std::path::Path) -> Self {
        // SAFETY: takes nothing.
        let taken = unsafe { GetLogicalDrives() };
        let free = (0..26).rev().find(|i| taken & (1 << i) == 0).unwrap();
        let letter = Letter(char::from(b'A' + free as u8), HSTRING::from(folder));
        // SAFETY: both names are NUL-terminated and outlive the call.
        unsafe { DefineDosDeviceW(Default::default(), &letter.name(), &letter.1) }.unwrap();
        letter
    }

    fn name(&self) -> HSTRING {
        HSTRING::from(format!("{}:", self.0))
    }
}

impl Drop for Letter {
    fn drop(&mut self) {
        let flags = DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE;
        // SAFETY: as in `new`.
        let _ = unsafe { DefineDosDeviceW(flags, &self.name(), &self.1) };
    }
}

/// A drive that comes is listed, and one that goes is not.
#[test]
fn a_drive_letter_comes_and_goes() {
    let _alone = DRIVES.lock();
    let folder = tempfile::tempdir().unwrap();
    let letter = Letter::new(folder.path());
    let own = letter.0;
    let listed = || volumes().iter().any(|(letter, _)| *letter == own);
    assert!(listed());
    drop(letter);
    assert!(!listed());
}

/// Windows says when a drive comes and when it goes.
#[test]
fn windows_tells_of_drives() {
    let _alone = DRIVES.lock();
    let (told, heard) = mpsc::channel();
    assert!(!updates_live());
    // Windows may have more to say once the test is over.
    watch(move || {
        let _ = told.send(());
    });
    assert!(updates_live());
    let hear = |what: &str| {
        let said = heard.recv_timeout(Duration::from_secs(30));
        said.unwrap_or_else(|_| panic!("nothing said of {what}"));
        while heard.recv_timeout(Duration::from_secs(1)).is_ok() {}
    };
    let folder = tempfile::tempdir().unwrap();
    let letter = Letter::new(folder.path());
    hear("a drive that came");
    drop(letter);
    hear("a drive that went");
}

/// A network drive that does not answer holds up neither the list nor the
/// others, is asked once, and shows once it answers.
#[test]
fn a_network_drive_that_hangs_holds_nothing_up() {
    static HANGS: AtomicBool = AtomicBool::new(true);
    static ASKED: Mutex<Vec<char>> = Mutex::new(Vec::new());
    fn read(letter: char) -> Option<Volume> {
        ASKED.lock().unwrap().push(letter);
        while letter == 'X' && HANGS.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        (letter != 'Z').then(|| Volume {
            label: letter.to_string(),
            ..Volume::default()
        })
    }
    static NEWS: AtomicUsize = AtomicUsize::new(0);
    let news = || NEWS.load(Ordering::SeqCst);
    let remotes: &'static Remotes = Box::leak(Box::default());
    let list = |letters: &[char], wait: u64| -> Vec<char> {
        remotes.ask_with(letters, read, || {
            NEWS.fetch_add(1, Ordering::SeqCst);
        });
        let answers = remotes.answers(letters, Duration::from_millis(wait));
        answers.into_iter().map(|(letter, _)| letter).collect()
    };
    let started = Instant::now();
    assert_eq!(list(&['X', 'Y', 'Z'], 300), ['Y'], "Z cannot be opened");
    assert_eq!(list(&['X', 'Y'], 300), ['Y']);
    assert!(started.elapsed() < Duration::from_secs(10));
    let asked = ASKED.lock().unwrap().iter().filter(|l| **l == 'X').count();
    assert_eq!(asked, 1, "one thread, however often it is listed");

    // Y alone has said something, and only once.
    assert_eq!(news(), 1);
    HANGS.store(false, Ordering::SeqCst);
    let started = Instant::now();
    while news() < 2 {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "X is not told of"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(list(&['X', 'Y'], 60_000), ['X', 'Y']);
    // Hanging again, it has what it last had.
    HANGS.store(true, Ordering::SeqCst);
    assert_eq!(list(&['X', 'Y'], 100), ['X', 'Y']);
    HANGS.store(false, Ordering::SeqCst);
    assert_eq!(news(), 2, "the same again is no news");
}

#[test]
fn wsl_distributions_are_read_from_the_registry() {
    let key = HSTRING::from(format!(
        r"Software\TauriExplorerTest-{}",
        std::process::id()
    ));
    let set = |subkey: &str, name: PCWSTR, kind: REG_VALUE_TYPE, value: &[u8]| {
        let path = HSTRING::from(format!("{key}{subkey}"));
        let (data, size) = (value.as_ptr().cast(), value.len() as u32);
        // SAFETY: the names are NUL-terminated and the data has the size told.
        let set =
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &path, name, kind.0, Some(data), size) };
        assert_eq!(set, ERROR_SUCCESS);
    };
    let wide = |text: &str| -> Vec<u8> {
        (text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes)).collect()
    };
    let list = || distributions_in(PCWSTR(key.as_ptr()));
    assert_eq!(list(), Vec::<String>::new(), "WSL was never used");
    for (id, name, state) in [
        ("{1}", "docker-desktop", 1u32),
        ("{2}", "Ubuntu-24.04", 1),
        ("{3}", "Half", 3),
    ] {
        let subkey = format!(r"\{id}");
        set(&subkey, w!("DistributionName"), REG_SZ, &wide(name));
        set(&subkey, w!("State"), REG_DWORD, &state.to_le_bytes());
    }
    set("", w!("DefaultDistribution"), REG_SZ, &wide("{2}"));
    let listed = list();
    // SAFETY: the test's own key.
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &key) };
    assert_eq!(listed, ["Ubuntu-24.04", "docker-desktop"]);
}
