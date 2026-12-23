//! A program using the Open dialog through the built DLL, with this same
//! executable standing in for Tauri Explorer. The cases that end in Windows'
//! own dialog show it for a moment: its first event closes it.
//! Run `cargo build --release` first: the test loads the built DLL.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    if std::env::args().any(|a| a == "--file-dialog") {
        return windows_test::stand_in();
    }
    windows_test::run();
}

#[cfg(windows)]
mod windows_test {
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use serde_json::{json, Value};
    use windows::core::{implement, s, w, Interface, Ref, Result, GUID, HRESULT, HSTRING};
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND, LPARAM, LRESULT, S_FALSE, WPARAM};
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Registry::{RegDeleteKeyValueW, HKEY_CURRENT_USER};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer, PostMessageW, RegisterClassW,
        SetTimer, WINDOW_EX_STYLE, WM_APP, WNDCLASSW, WS_OVERLAPPED,
    };

    const CLIENT: GUID = GUID::from_u128(0x7e57_0000_2357_4000_8000_0000_0000_2357);
    /// What the closing handler ends Windows' dialog with.
    const WINDOWS_SHOWN: HRESULT = HRESULT(0xA000_2357_u32 as i32);

    /// Saves the request and answers as `STAND_IN` says.
    pub fn stand_in() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        let log = std::env::var("STAND_IN_LOG").unwrap();
        let earlier = std::fs::read_to_string(&log).unwrap_or_default();
        std::fs::write(&log, earlier + &line).unwrap();
        match std::env::var("STAND_IN").unwrap().as_str() {
            "crash" => std::process::exit(3),
            "garbage" => println!("hello"),
            "crash after opening" => println!("ready"),
            answer => {
                println!("ready");
                std::thread::sleep(std::time::Duration::from_millis(300));
                println!("{answer}");
            }
        }
    }

    #[implement(IFileDialogEvents)]
    struct Events {
        refusals: Cell<u32>,
        asked: Rc<Cell<u32>>,
    }
    #[allow(non_snake_case)]
    impl IFileDialogEvents_Impl for Events_Impl {
        fn OnFileOk(&self, dialog: Ref<IFileDialog>) -> Result<()> {
            self.asked.set(self.asked.get() + 1);
            // Programs read the choice here.
            unsafe { dialog.ok()?.GetResult()? };
            match self.refusals.get() {
                0 => Ok(()),
                n => {
                    self.refusals.set(n - 1);
                    Err(windows::core::Error::from_hresult(S_FALSE))
                }
            }
        }
        fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
            Ok(())
        }
        fn OnFolderChange(&self, dialog: Ref<IFileDialog>) -> Result<()> {
            unsafe { dialog.ok()?.Close(WINDOWS_SHOWN) }
        }
        fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> {
            Ok(())
        }
        fn OnShareViolation(
            &self,
            _: Ref<IFileDialog>,
            _: Ref<IShellItem>,
        ) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
            Ok(FDESVR_DEFAULT)
        }
        fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
            Ok(())
        }
        fn OnOverwrite(
            &self,
            _: Ref<IFileDialog>,
            _: Ref<IShellItem>,
        ) -> Result<FDE_OVERWRITE_RESPONSE> {
            Ok(FDEOR_DEFAULT)
        }
    }

    /// A program that always has a message waiting.
    unsafe extern "system" fn busy(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if message == WM_APP {
            let _ = PostMessageW(Some(window), WM_APP, w, l);
            return LRESULT(0);
        }
        DefWindowProcW(window, message, w, l)
    }

    struct Bench {
        dir: tempfile::TempDir,
        factory: IClassFactory,
        owner: HWND,
    }

    thread_local! {
        /// Whether the owner could be used while the picker was open.
        static ENABLED: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "system" fn tick(owner: HWND, _: u32, _: usize, _: u32) {
        ENABLED.with_borrow_mut(|seen| seen.push(IsWindowEnabled(owner).as_bool()));
    }

    impl Bench {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let me = std::env::current_exe().unwrap();
            let built = me
                .ancestors()
                .map(|dir| dir.join("explorer_file_dialog.dll"))
                .find(|dll| dll.is_file())
                .expect("the DLL is built first");
            let dll = dir.path().join("explorer_file_dialog.dll");
            std::fs::copy(built, &dll).unwrap();
            std::fs::write(dir.path().join("app.txt"), me.to_str().unwrap()).unwrap();
            std::env::set_var("STAND_IN_LOG", dir.path().join("requests"));
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
                let library = LoadLibraryW(&HSTRING::from(dll.as_path())).unwrap();
                let get: unsafe extern "system" fn(
                    *const GUID,
                    *const GUID,
                    *mut *mut c_void,
                ) -> HRESULT =
                    std::mem::transmute(GetProcAddress(library, s!("DllGetClassObject")).unwrap());
                let mut factory = std::ptr::null_mut();
                get(&FileOpenDialog, &IClassFactory::IID, &mut factory).unwrap();
                let owner = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!("owner"),
                    WS_OVERLAPPED,
                    0,
                    0,
                    10,
                    10,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
                Self {
                    dir,
                    factory: IClassFactory::from_raw(factory),
                    owner,
                }
            }
        }

        fn file(&self, name: &str) -> PathBuf {
            let path = self.dir.path().join(name);
            std::fs::write(&path, "").unwrap();
            path
        }

        fn requests(&self) -> Vec<Value> {
            let log = self.dir.path().join("requests");
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            let _ = std::fs::remove_file(log);
            text.lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }

        fn dialog(&self, stand_in: &str, refusals: u32) -> (IFileOpenDialog, Rc<Cell<u32>>) {
            std::env::set_var("STAND_IN", stand_in);
            let asked = Rc::new(Cell::new(0));
            let events: IFileDialogEvents = Events {
                refusals: Cell::new(refusals),
                asked: asked.clone(),
            }
            .into();
            unsafe {
                let dialog: IFileOpenDialog = self.factory.CreateInstance(None).unwrap();
                dialog.SetClientGuid(&CLIENT).unwrap();
                dialog.Advise(&events).unwrap();
                (dialog, asked)
            }
        }

        fn show(&self, dialog: &IFileOpenDialog) -> HRESULT {
            let shown = unsafe { dialog.Show(Some(self.owner)) };
            assert!(
                unsafe { IsWindowEnabled(self.owner) }.as_bool(),
                "the owner works again"
            );
            shown.map_or_else(|e| e.code(), |()| HRESULT(0))
        }
    }

    fn answer(paths: &[&Path], filter: usize) -> String {
        json!({ "paths": paths, "filter": filter }).to_string()
    }

    fn path_of(item: &IShellItem) -> PathBuf {
        unsafe {
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).unwrap();
            let path = PathBuf::from(name.to_string().unwrap());
            CoTaskMemFree(Some(name.0 as _));
            path
        }
    }

    pub fn run() {
        let bench = Bench::new();
        forget_folder();
        unsafe {
            chosen_files_are_the_dialogs_results(&bench);
            a_later_dialog_starts_where_the_last_choice_was(&bench);
            cancelling_and_refusing(&bench);
            a_busy_program_still_gets_its_answer(&bench);
            a_shortcut_is_its_target(&bench);
            windows_dialog_stands_in(&bench);
            let _ = DestroyWindow(bench.owner);
        }
        forget_folder();
        println!("dialog: all passed");
    }

    fn forget_folder() {
        let name = HSTRING::from(format!("{CLIENT:?}"));
        let _ = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Tauri Explorer\File Dialog"),
                &name,
            )
        };
    }

    unsafe fn chosen_files_are_the_dialogs_results(bench: &Bench) {
        let (a, b) = (bench.file("a b.png"), bench.file("ünï.jpg"));
        let (dialog, asked) = bench.dialog(&answer(&[&a, &b], 1), 0);
        let types = [
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("Pictures"),
                pszSpec: w!("*.png;*.jpg"),
            },
        ];
        dialog.SetFileTypes(&types).unwrap();
        dialog.SetTitle(w!("Pick pictures")).unwrap();
        let options = dialog.GetOptions().unwrap();
        dialog.SetOptions(options | FOS_ALLOWMULTISELECT).unwrap();
        let folder: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(bench.dir.path()), None::<&IBindCtx>)
                .unwrap();
        dialog.SetFolder(&folder).unwrap();

        SetTimer(Some(bench.owner), 1, 50, Some(tick));
        assert_eq!(bench.show(&dialog), HRESULT(0));
        let _ = KillTimer(Some(bench.owner), 1);
        let seen = ENABLED.take();
        assert!(!seen.is_empty(), "the program kept handling its messages");
        assert!(!seen.contains(&true), "its window was not usable meanwhile");

        assert_eq!(asked.get(), 1, "the program was asked about the choice");
        let items = dialog.GetResults().unwrap();
        assert_eq!(items.GetCount().unwrap(), 2);
        assert_eq!(path_of(&items.GetItemAt(0).unwrap()), a);
        assert_eq!(path_of(&items.GetItemAt(1).unwrap()), b);
        assert_eq!(path_of(&dialog.GetResult().unwrap()), a);
        assert_eq!(path_of(&dialog.GetFolder().unwrap()), bench.dir.path());
        assert_eq!(dialog.GetFileTypeIndex().unwrap(), 2);
        // The older interface is the same object.
        let old: IFileDialog = dialog.cast().unwrap();
        assert_eq!(path_of(&old.GetResult().unwrap()), a);

        let request = bench.requests().remove(0);
        assert_eq!(request["title"], "Pick pictures");
        assert_eq!(request["multiple"], true);
        assert_eq!(request["directory"], false);
        assert_eq!(request["folder"], bench.dir.path().to_str().unwrap());
        assert_eq!(request["owner"], bench.owner.0 as isize);
        assert_eq!(request["filters"][0]["extensions"], json!([]));
        assert_eq!(request["filters"][1]["extensions"], json!(["png", "jpg"]));
    }

    unsafe fn a_later_dialog_starts_where_the_last_choice_was(bench: &Bench) {
        let (dialog, _) = bench.dialog(&answer(&[], 0), 0);
        assert_eq!(bench.show(&dialog), ERROR_CANCELLED.to_hresult());
        let request = bench.requests().remove(0);
        assert_eq!(request["folder"], bench.dir.path().to_str().unwrap());
    }

    unsafe fn cancelling_and_refusing(bench: &Bench) {
        let (dialog, asked) = bench.dialog(&answer(&[], 0), 0);
        assert_eq!(bench.show(&dialog), ERROR_CANCELLED.to_hresult());
        assert_eq!(asked.get(), 0);
        assert!(dialog.GetResult().is_err());
        bench.requests();

        let file = bench.file("c.txt");
        let (dialog, asked) = bench.dialog(&answer(&[&file], 0), 1);
        assert_eq!(bench.show(&dialog), HRESULT(0));
        assert_eq!(asked.get(), 2);
        assert_eq!(bench.requests().len(), 2, "a refused choice asks again");
    }

    unsafe fn a_busy_program_still_gets_its_answer(bench: &Bench) {
        let class = WNDCLASSW {
            lpfnWndProc: Some(busy),
            lpszClassName: w!("busy"),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("busy"),
            w!("busy"),
            WS_OVERLAPPED,
            0,
            0,
            10,
            10,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        PostMessageW(Some(window), WM_APP, WPARAM(0), LPARAM(0)).unwrap();
        let file = bench.file("busy.txt");
        let (dialog, _) = bench.dialog(&answer(&[&file], 0), 0);
        assert_eq!(bench.show(&dialog), HRESULT(0));
        let _ = DestroyWindow(window);
        bench.requests();
    }

    unsafe fn a_shortcut_is_its_target(bench: &Bench) {
        let target = bench.file("target.txt");
        let shortcut = bench.dir.path().join("Shortcut.lnk");
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(target.as_path())).unwrap();
        let file: IPersistFile = link.cast().unwrap();
        file.Save(&HSTRING::from(shortcut.as_path()), true).unwrap();
        for (more, want) in [
            (FILEOPENDIALOGOPTIONS(0), &target),
            (FOS_NODEREFERENCELINKS, &shortcut),
        ] {
            let (dialog, _) = bench.dialog(&answer(&[&shortcut], 0), 0);
            dialog
                .SetOptions(dialog.GetOptions().unwrap() | more)
                .unwrap();
            assert_eq!(bench.show(&dialog), HRESULT(0));
            assert_eq!(&path_of(&dialog.GetResult().unwrap()), want);
        }
        bench.requests();
    }

    unsafe fn windows_dialog_stands_in(bench: &Bench) {
        for stand_in in ["crash", "garbage", "crash after opening"] {
            let (dialog, _) = bench.dialog(stand_in, 0);
            assert_eq!(bench.show(&dialog), WINDOWS_SHOWN, "{stand_in}");
        }
        let gone = bench.dir.path().join("gone.txt");
        let (dialog, _) = bench.dialog(&answer(&[&gone], 0), 0);
        assert_eq!(
            bench.show(&dialog),
            WINDOWS_SHOWN,
            "a file that is not there"
        );
        bench.requests();

        // The usual way to choose a folder with an Open dialog.
        let (dialog, _) = bench.dialog(&answer(&[], 0), 0);
        dialog.SetOptions(FOS_FORCEFILESYSTEM).unwrap();
        dialog.SetFileName(w!("Select folder")).unwrap();
        assert_eq!(
            bench.show(&dialog),
            WINDOWS_SHOWN,
            "a name that need not exist"
        );

        let (dialog, _) = bench.dialog(&answer(&[], 0), 0);
        let controls: IFileDialogCustomize = dialog.cast().unwrap();
        controls.AddCheckButton(7, w!("Read only"), true).unwrap();
        assert_eq!(
            bench.show(&dialog),
            WINDOWS_SHOWN,
            "the program's own controls"
        );
        assert!(controls.GetCheckButtonState(7).unwrap().as_bool());
        assert!(bench.requests().is_empty(), "the picker was not tried");

        std::fs::write(bench.dir.path().join("app.txt"), r"C:\nowhere\app.exe").unwrap();
        let (dialog, _) = bench.dialog(&answer(&[], 0), 0);
        assert_eq!(bench.show(&dialog), WINDOWS_SHOWN, "Tauri Explorer is gone");
    }
}
