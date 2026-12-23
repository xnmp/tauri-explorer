//! Windows' `FileOpenDialog` class, shown by Tauri Explorer (#2357).
//!
//! Windows has no setting for another file picker, so this DLL is registered
//! for the user in place of that class and is loaded into the programs that
//! open files. It must never cost them their Open dialog: every object wraps
//! the real Windows dialog, which gets each call, and is shown whenever the
//! picker cannot be (`dialog::Dialog::pick`). A panic here would end the
//! program it is loaded into, so nothing in this crate may panic.

#[cfg(windows)]
mod dialog;
#[cfg(windows)]
mod picker;
#[allow(dead_code)]
#[path = "../../explorer-gpui/src/domain/file_dialog.rs"]
mod protocol;

#[cfg(windows)]
mod class {
    use std::ffi::c_void;

    use windows::core::{implement, s, w, Interface, Ref, BOOL, GUID, HRESULT};
    use windows::Win32::Foundation::{
        CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, S_FALSE,
    };
    use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog};

    type GetClassObject =
        unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

    /// Windows' own dialog, from the DLL its class names rather than through
    /// the registration this one replaces.
    fn windows_dialog() -> windows::core::Result<IFileOpenDialog> {
        // SAFETY: comdlg32 exports DllGetClassObject with this signature and
        // stays loaded.
        unsafe {
            let library = LoadLibraryExW(w!("comdlg32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
            let export = GetProcAddress(library, s!("DllGetClassObject"))
                .ok_or_else(windows::core::Error::from_thread)?;
            let export: GetClassObject = std::mem::transmute(export);
            let mut factory = std::ptr::null_mut();
            export(&FileOpenDialog, &IClassFactory::IID, &mut factory).ok()?;
            IClassFactory::from_raw(factory).CreateInstance(None)
        }
    }

    #[implement(IClassFactory)]
    struct Factory;

    impl IClassFactory_Impl for Factory_Impl {
        fn CreateInstance(
            &self,
            outer: Ref<windows::core::IUnknown>,
            iid: *const GUID,
            object: *mut *mut c_void,
        ) -> windows::core::Result<()> {
            if object.is_null() || iid.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: both pointers were checked, and are the caller's.
            unsafe { *object = std::ptr::null_mut() };
            if !outer.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let real = windows_dialog()?;
            let ours: IFileOpenDialog = crate::dialog::Dialog::new(real.clone()).into();
            // SAFETY: as above. An interface only Windows' dialog has gets
            // Windows' dialog.
            unsafe {
                if ours.query(iid, object).is_err() {
                    real.query(iid, object).ok()?;
                }
            }
            Ok(())
        }

        fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
            Ok(())
        }
    }

    /// # Safety
    /// COM calls this with valid pointers.
    #[no_mangle]
    unsafe extern "system" fn DllGetClassObject(
        class: *const GUID,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> HRESULT {
        if class.is_null() || iid.is_null() || object.is_null() {
            return E_POINTER;
        }
        *object = std::ptr::null_mut();
        if *class != FileOpenDialog {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = Factory.into();
        factory.query(iid, object)
    }

    /// Stays loaded: a thread of ours may still be reading a picker's answer.
    #[no_mangle]
    extern "system" fn DllCanUnloadNow() -> HRESULT {
        S_FALSE
    }
}
