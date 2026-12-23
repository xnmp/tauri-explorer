//! Makes this app the user's Open dialog on Windows (#2357), by registering
//! the component in `crates/explorer-file-dialog` for the user in place of
//! Windows' `FileOpenDialog` class. Programs load it from its own folder,
//! outside the install, so neither an update nor an uninstall takes it from
//! under them: without the app it shows Windows' own dialog.

use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};
use windows_sys::Win32::Foundation::{FreeLibrary, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
use windows_sys::Win32::System::Registry::{
    RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_AMD64;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};

const CLASS: &str = r"Software\Classes\CLSID\{DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7}";
const DLL: &str = "explorer_file_dialog.dll";

/// Where the component lives, one folder for each version of it.
fn home() -> io::Result<PathBuf> {
    dirs::data_local_dir()
        .map(|dir| dir.join("tauri-explorer-file-dialog"))
        .ok_or_else(|| io::Error::other("no local data folder"))
}

/// Registers `dll` to open this executable's picker.
pub fn register(dll: &[u8]) -> io::Result<()> {
    register_in(CLASS, &home()?, dll, &std::env::current_exe()?, loads)
}

/// Gives the dialog back to Windows, unless another program has taken it.
pub fn unregister() -> io::Result<()> {
    unregister_in(CLASS, &home()?)
}

/// Whether this machine's own programs can load `dll`. Registered and refused
/// (by Smart App Control or a policy, or on an ARM machine, where this build is
/// emulated), it would leave them without any Open dialog.
fn loads(dll: &Path) -> io::Result<()> {
    let (mut process, mut native) = (0, 0);
    let path = wide(&dll.to_string_lossy());
    // SAFETY: the out pointers and the NUL-terminated path outlive the calls.
    unsafe {
        if IsWow64Process2(GetCurrentProcess(), &mut process, &mut native) == 0 {
            return Err(io::Error::last_os_error());
        }
        if native != IMAGE_FILE_MACHINE_AMD64 {
            return Err(io::Error::other("this needs a 64-bit Intel or AMD machine"));
        }
        let library = LoadLibraryW(path.as_ptr());
        if library.is_null() {
            return Err(io::Error::last_os_error());
        }
        FreeLibrary(library);
    }
    Ok(())
}

fn register_in(
    class: &str,
    home: &Path,
    dll: &[u8],
    app: &Path,
    loads: fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    if dll.is_empty() {
        return Err(io::Error::other("this build has no Open dialog component"));
    }
    if registered(class).is_some_and(|other| !other.starts_with(home)) {
        return Err(io::Error::other(
            "another program already replaces the Open dialog",
        ));
    }
    let folder = home.join(&hex::encode(Sha256::digest(dll))[..16]);
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(DLL);
    // A program may have it loaded, and by its folder's name it is the same.
    if std::fs::read(&path).ok().as_deref() != Some(dll) {
        std::fs::write(&path, dll)?;
    }
    let app = app
        .to_str()
        .ok_or_else(|| io::Error::other("the app's path is not Unicode"))?;
    std::fs::write(folder.join("app.txt"), app)?;
    loads(&path)?;
    let server = format!(r"{class}\InprocServer32");
    set(&server, "ThreadingModel", "Apartment")?;
    // Last: from here on programs load it.
    set(&server, "", &path.to_string_lossy())
}

/// Unregisters and returns the exit status when `--unregister-file-dialog`
/// was passed, as the uninstallers do; `None` lets the app start normally.
pub fn unregister_if_requested() -> Option<i32> {
    std::env::args_os()
        .any(|a| a == "--unregister-file-dialog")
        .then(|| i32::from(unregister().is_err()))
}

fn unregister_in(class: &str, home: &Path) -> io::Result<()> {
    if !registered(class).is_some_and(|dll| dll.starts_with(home)) {
        return Ok(());
    }
    // SAFETY: the name is NUL-terminated and outlives the call.
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(class).as_ptr()) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

/// The DLL the user's registration names.
fn registered(class: &str) -> Option<PathBuf> {
    let mut path = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&path) as u32;
    // SAFETY: the names are NUL-terminated, and the buffer and its size
    // outlive the call.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(&format!(r"{class}\InprocServer32")).as_ptr(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            path.as_mut_ptr() as _,
            &mut bytes,
        )
    };
    let end = path.iter().position(|c| *c == 0)?;
    (read == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&path[..end]).into())
}

fn set(key: &str, name: &str, value: &str) -> io::Result<()> {
    let value = wide(value);
    // SAFETY: every string is NUL-terminated and outlives the call.
    let set = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            REG_SZ,
            value.as_ptr() as _,
            std::mem::size_of_val(value.as_slice()) as u32,
        )
    };
    match set {
        ERROR_SUCCESS => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A class of the test's own, gone when it ends.
    struct Class(String);
    impl Drop for Class {
        fn drop(&mut self) {
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(&self.0).as_ptr()) };
        }
    }
    fn class(name: &str) -> Class {
        let id = std::process::id();
        Class(format!(r"Software\Tauri Explorer\Tests\{name}-{id}"))
    }

    #[test]
    fn registering_installs_the_component_and_unregistering_forgets_it() {
        let (class, home) = (class("own"), tempfile::tempdir().unwrap());
        let app = Path::new(r"C:\Apps\tauri-explorer.exe");
        register_in(&class.0, home.path(), b"one", app, |_| Ok(())).unwrap();
        let first = registered(&class.0).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        let named = std::fs::read_to_string(first.with_file_name("app.txt")).unwrap();
        assert_eq!(Path::new(&named), app);

        // An update's component goes beside the one programs have loaded.
        register_in(&class.0, home.path(), b"two", app, |_| Ok(())).unwrap();
        let second = registered(&class.0).unwrap();
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        assert_eq!(std::fs::read(&first).unwrap(), b"one");

        unregister_in(&class.0, home.path()).unwrap();
        assert_eq!(registered(&class.0), None);
        unregister_in(&class.0, home.path()).unwrap();
        assert!(second.is_file(), "a program may still have it loaded");
    }

    #[test]
    fn a_component_windows_will_not_load_is_not_registered() {
        let (class, home) = (class("refused"), tempfile::tempdir().unwrap());
        assert!(register_in(&class.0, home.path(), b"not a DLL", Path::new("a"), loads).is_err());
        assert_eq!(registered(&class.0), None);
    }

    #[test]
    fn another_programs_registration_is_left_alone() {
        let (class, home) = (class("other"), tempfile::tempdir().unwrap());
        let server = format!(r"{}\InprocServer32", class.0);
        set(&server, "", r"C:\Other\dialog.dll").unwrap();
        assert!(register_in(&class.0, home.path(), b"one", Path::new("a"), |_| Ok(())).is_err());
        unregister_in(&class.0, home.path()).unwrap();
        assert_eq!(
            registered(&class.0).unwrap(),
            Path::new(r"C:\Other\dialog.dll")
        );
    }
}
