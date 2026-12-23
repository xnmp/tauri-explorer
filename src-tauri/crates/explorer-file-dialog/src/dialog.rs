//! The dialog object programs get: Windows' own dialog, with the picker's
//! answer in place of its results once the picker has given one.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use windows::core::{
    implement, w, IUnknownImpl as _, Interface, Ref, Result, BOOL, GUID, HRESULT, HSTRING, PCWSTR,
    PWSTR,
};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND, S_FALSE};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
use windows::Win32::UI::Shell::*;

use crate::protocol::{Filter, Reply, Request};

/// Where each program last chose a file, as Windows' dialog remembers it.
const FOLDERS: PCWSTR = w!(r"Software\Tauri Explorer\File Dialog");

#[derive(Default)]
struct State {
    title: String,
    filters: Vec<Filter>,
    /// The program chose the folder to start in.
    folder: bool,
    /// The program asked for something only Windows' dialog can show.
    windows_only: bool,
    /// The program suggested a file name.
    named: bool,
    client: Option<GUID>,
    events: Vec<(u32, IFileDialogEvents)>,
    closed: Option<HRESULT>,
    picked: Option<Picked>,
}

#[derive(Clone)]
struct Picked {
    items: IShellItemArray,
    filter: u32,
}

#[implement(IFileOpenDialog, IFileDialog2, IFileDialogCustomize, Agile = false)]
pub struct Dialog {
    real: IFileOpenDialog,
    state: Mutex<State>,
}

fn text(p: &PCWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a caller's string argument is NUL-terminated.
    String::from_utf16_lossy(unsafe { p.as_wide() })
}

/// Takes ownership of a string COM allocated.
fn owned(p: PWSTR) -> String {
    let out = text(&PCWSTR(p.0));
    // SAFETY: the callee gave us the allocation.
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    out
}

fn file_path(item: &IShellItem) -> Option<String> {
    // SAFETY: plain COM call.
    unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
        .ok()
        .map(owned)
}

/// The chosen items; a shortcut is its target unless `links`.
fn shell_items(paths: &[String], links: bool) -> Result<IShellItemArray> {
    let mut ids: Vec<*const ITEMIDLIST> = Vec::with_capacity(paths.len());
    let id = |path: &String| -> Result<*mut ITEMIDLIST> {
        // SAFETY: plain COM calls.
        unsafe {
            let mut item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(path), None::<&IBindCtx>)?;
            if !links && path.to_ascii_lowercase().ends_with(".lnk") {
                item = item.BindToHandler(None::<&IBindCtx>, &BHID_LinkTargetItem)?;
            }
            SHGetIDListFromObject(&item)
        }
    };
    let parsed = paths.iter().try_for_each(|path| {
        ids.push(id(path)?);
        Ok(())
    });
    // SAFETY: every id was allocated by SHGetIDListFromObject.
    unsafe {
        let items = parsed.and_then(|()| SHCreateShellItemArrayFromIDLists(&ids));
        for id in ids {
            CoTaskMemFree(Some(id as _));
        }
        items
    }
}

impl Dialog {
    pub fn new(real: IFileOpenDialog) -> Self {
        Self {
            real,
            state: Mutex::default(),
        }
    }

    /// Held for a field's worth of work, never across a call into COM.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn picked(&self) -> Option<Picked> {
        self.state().picked.clone()
    }

    fn picked_item(&self) -> Option<IShellItem> {
        // SAFETY: plain COM call.
        unsafe { self.picked()?.items.GetItemAt(0) }.ok()
    }

    fn customize(&self) -> Result<IFileDialogCustomize> {
        self.real.cast()
    }

    /// As `customize`, for a call that puts a control in the dialog.
    fn customized(&self) -> Result<IFileDialogCustomize> {
        self.state().windows_only = true;
        self.customize()
    }

    /// The name this program's last folder is kept under.
    fn memory_key(&self) -> HSTRING {
        let client = self.state().client;
        match client {
            Some(guid) => HSTRING::from(format!("{guid:?}")),
            None => std::env::current_exe()
                .map(|exe| HSTRING::from(exe.as_path()))
                .unwrap_or_default(),
        }
    }

    fn start_folder(&self) -> Option<String> {
        if !self.state().folder {
            let mut path = [0u16; 1024];
            let mut bytes = std::mem::size_of_val(&path) as u32;
            // SAFETY: the buffer and its size outlive the call.
            let read = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    FOLDERS,
                    &self.memory_key(),
                    RRF_RT_REG_SZ,
                    None,
                    Some(path.as_mut_ptr() as _),
                    Some(&mut bytes),
                )
            };
            if read.is_ok() {
                return Some(text(&PCWSTR(path.as_ptr())));
            }
        }
        // SAFETY: plain COM call.
        file_path(&unsafe { self.real.GetFolder() }.ok()?)
    }

    fn remember(&self, path: &str, directory: bool) {
        let folder = if directory {
            Some(Path::new(path))
        } else {
            Path::new(path).parent()
        };
        let Some(folder) = folder else { return };
        let value = HSTRING::from(folder);
        // The terminating NUL is part of the value.
        let bytes = (value.len() + 1) * 2;
        // SAFETY: `value` is NUL-terminated and outlives the call.
        let _ = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                FOLDERS,
                &self.memory_key(),
                REG_SZ.0,
                Some(value.as_ptr() as _),
                bytes as u32,
            )
        };
    }

    /// Asks the picker; `None` when Windows' dialog has to be shown instead.
    /// An empty reply is a cancel.
    fn pick(&self, owner: HWND) -> Option<(Reply, Option<Picked>)> {
        // SAFETY: plain COM calls.
        let (options, index) = unsafe {
            (
                self.real.GetOptions().ok()?,
                self.real.GetFileTypeIndex().unwrap_or(1),
            )
        };
        let folder = self.start_folder();
        let request = {
            let state = self.state();
            // The picker chooses what exists; it takes no typed name.
            let named = options.contains(FOS_NOVALIDATE)
                || (state.named && !options.contains(FOS_FILEMUSTEXIST));
            if state.windows_only || (named && !options.contains(FOS_PICKFOLDERS)) {
                return None;
            }
            Request {
                title: state.title.clone(),
                multiple: options.contains(FOS_ALLOWMULTISELECT),
                directory: options.contains(FOS_PICKFOLDERS),
                folder,
                filters: state.filters.clone(),
                filter: index.saturating_sub(1) as usize,
                owner: owner.0 as isize,
            }
        };
        let reply = crate::picker::run(owner, &request, &|| self.state().closed.is_some())?;
        let Some(first) = reply.paths.first() else {
            return Some((reply, None));
        };
        let items = shell_items(&reply.paths, options.contains(FOS_NODEREFERENCELINKS)).ok()?;
        self.remember(first, request.directory);
        let filter = reply.filter as u32 + 1;
        Some((reply, Some(Picked { items, filter })))
    }

    /// Whether the program takes the choice (`IFileDialogEvents::OnFileOk`).
    fn accepted(&self, dialog: &IFileOpenDialog) -> bool {
        let events = self.state().events.clone();
        events.iter().all(|(_, events)| {
            // Through the vtable: the wrapper hides S_FALSE, the refusal.
            // SAFETY: both pointers are live interfaces of the named types.
            let answer =
                unsafe { (Interface::vtable(events).OnFileOk)(events.as_raw(), dialog.as_raw()) };
            answer != S_FALSE
        })
    }
}

impl IModalWindow_Impl for Dialog_Impl {
    fn Show(&self, owner: HWND) -> Result<()> {
        {
            let mut state = self.state();
            state.picked = None;
            state.closed = None;
        }
        loop {
            let Some((_, picked)) = self.pick(owner) else {
                // SAFETY: plain COM call.
                return unsafe { self.real.Show(Some(owner)) };
            };
            let chosen = picked.is_some();
            self.state().picked = picked;
            let accepted = chosen && self.accepted(&self.to_interface());
            // By a program's timer, or by its answer to the choice.
            let closed = self.state().closed;
            if let Some(closed) = closed {
                return closed.ok();
            }
            if !chosen {
                return Err(ERROR_CANCELLED.to_hresult().into());
            }
            if accepted {
                return Ok(());
            }
            self.state().picked = None;
        }
    }
}

// Everything below passes each call on. SAFETY for each `unsafe` block: the
// arguments are the caller's own, handed to the same method.
impl IFileDialog_Impl for Dialog_Impl {
    fn SetFileTypes(&self, count: u32, types: *const COMDLG_FILTERSPEC) -> Result<()> {
        if types.is_null() {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let types = unsafe { std::slice::from_raw_parts(types, count as usize) };
        unsafe { self.real.SetFileTypes(types)? };
        self.state().filters = types
            .iter()
            .map(|t| Filter::new(text(&t.pszName), &text(&t.pszSpec)))
            .collect();
        Ok(())
    }
    fn SetFileTypeIndex(&self, index: u32) -> Result<()> {
        unsafe { self.real.SetFileTypeIndex(index) }
    }
    fn GetFileTypeIndex(&self) -> Result<u32> {
        match self.picked() {
            Some(picked) => Ok(picked.filter),
            None => unsafe { self.real.GetFileTypeIndex() },
        }
    }
    fn Advise(&self, events: Ref<IFileDialogEvents>) -> Result<u32> {
        let events = events.ok()?;
        let cookie = unsafe { self.real.Advise(events)? };
        self.state().events.push((cookie, events.clone()));
        Ok(cookie)
    }
    fn Unadvise(&self, cookie: u32) -> Result<()> {
        // Released once the lock is: it is the program's object.
        let _gone = {
            let mut state = self.state();
            let at = state.events.iter().position(|(c, _)| *c == cookie);
            at.map(|at| state.events.remove(at))
        };
        unsafe { self.real.Unadvise(cookie) }
    }
    fn SetOptions(&self, options: FILEOPENDIALOGOPTIONS) -> Result<()> {
        unsafe { self.real.SetOptions(options) }
    }
    fn GetOptions(&self) -> Result<FILEOPENDIALOGOPTIONS> {
        unsafe { self.real.GetOptions() }
    }
    fn SetDefaultFolder(&self, item: Ref<IShellItem>) -> Result<()> {
        unsafe { self.real.SetDefaultFolder(item.as_ref()) }
    }
    fn SetFolder(&self, item: Ref<IShellItem>) -> Result<()> {
        unsafe { self.real.SetFolder(item.as_ref())? };
        self.state().folder = true;
        Ok(())
    }
    fn GetFolder(&self) -> Result<IShellItem> {
        match self.picked_item() {
            Some(item) => unsafe { item.GetParent() },
            None => unsafe { self.real.GetFolder() },
        }
    }
    fn GetCurrentSelection(&self) -> Result<IShellItem> {
        match self.picked_item() {
            Some(item) => Ok(item),
            None => unsafe { self.real.GetCurrentSelection() },
        }
    }
    fn SetFileName(&self, name: &PCWSTR) -> Result<()> {
        self.state().named = !text(name).is_empty();
        unsafe { self.real.SetFileName(*name) }
    }
    fn GetFileName(&self) -> Result<PWSTR> {
        match self.picked_item() {
            Some(item) => unsafe { item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) },
            None => unsafe { self.real.GetFileName() },
        }
    }
    fn SetTitle(&self, title: &PCWSTR) -> Result<()> {
        self.state().title = text(title);
        unsafe { self.real.SetTitle(*title) }
    }
    fn SetOkButtonLabel(&self, label: &PCWSTR) -> Result<()> {
        unsafe { self.real.SetOkButtonLabel(*label) }
    }
    fn SetFileNameLabel(&self, label: &PCWSTR) -> Result<()> {
        unsafe { self.real.SetFileNameLabel(*label) }
    }
    fn GetResult(&self) -> Result<IShellItem> {
        match self.picked_item() {
            Some(item) => Ok(item),
            None => unsafe { self.real.GetResult() },
        }
    }
    fn AddPlace(&self, item: Ref<IShellItem>, place: FDAP) -> Result<()> {
        unsafe { self.real.AddPlace(item.as_ref(), place) }
    }
    fn SetDefaultExtension(&self, extension: &PCWSTR) -> Result<()> {
        unsafe { self.real.SetDefaultExtension(*extension) }
    }
    fn Close(&self, result: HRESULT) -> Result<()> {
        self.state().closed = Some(result);
        unsafe { self.real.Close(result) }
    }
    fn SetClientGuid(&self, guid: *const GUID) -> Result<()> {
        unsafe { self.real.SetClientGuid(guid)? };
        self.state().client = unsafe { guid.as_ref() }.copied();
        Ok(())
    }
    fn ClearClientData(&self) -> Result<()> {
        unsafe { self.real.ClearClientData() }
    }
    fn SetFilter(&self, filter: Ref<IShellItemFilter>) -> Result<()> {
        self.state().windows_only = true;
        unsafe { self.real.SetFilter(filter.as_ref()) }
    }
}

impl IFileDialog2_Impl for Dialog_Impl {
    fn SetCancelButtonLabel(&self, label: &PCWSTR) -> Result<()> {
        unsafe {
            self.real
                .cast::<IFileDialog2>()?
                .SetCancelButtonLabel(*label)
        }
    }
    fn SetNavigationRoot(&self, item: Ref<IShellItem>) -> Result<()> {
        self.state().windows_only = true;
        unsafe {
            self.real
                .cast::<IFileDialog2>()?
                .SetNavigationRoot(item.as_ref())
        }
    }
}

impl IFileOpenDialog_Impl for Dialog_Impl {
    fn GetResults(&self) -> Result<IShellItemArray> {
        match self.picked() {
            Some(picked) => Ok(picked.items),
            None => unsafe { self.real.GetResults() },
        }
    }
    fn GetSelectedItems(&self) -> Result<IShellItemArray> {
        match self.picked() {
            Some(picked) => Ok(picked.items),
            None => unsafe { self.real.GetSelectedItems() },
        }
    }
}

impl IFileDialogCustomize_Impl for Dialog_Impl {
    fn EnableOpenDropDown(&self, dwidctl: u32) -> Result<()> {
        unsafe { self.customized()?.EnableOpenDropDown(dwidctl) }
    }
    fn AddMenu(&self, dwidctl: u32, pszlabel: &PCWSTR) -> Result<()> {
        unsafe { self.customized()?.AddMenu(dwidctl, *pszlabel) }
    }
    fn AddPushButton(&self, dwidctl: u32, pszlabel: &PCWSTR) -> Result<()> {
        unsafe { self.customized()?.AddPushButton(dwidctl, *pszlabel) }
    }
    fn AddComboBox(&self, dwidctl: u32) -> Result<()> {
        unsafe { self.customized()?.AddComboBox(dwidctl) }
    }
    fn AddRadioButtonList(&self, dwidctl: u32) -> Result<()> {
        unsafe { self.customized()?.AddRadioButtonList(dwidctl) }
    }
    fn AddCheckButton(&self, dwidctl: u32, pszlabel: &PCWSTR, bchecked: BOOL) -> Result<()> {
        unsafe {
            self.customized()?
                .AddCheckButton(dwidctl, *pszlabel, bchecked.as_bool())
        }
    }
    fn AddEditBox(&self, dwidctl: u32, psztext: &PCWSTR) -> Result<()> {
        unsafe { self.customized()?.AddEditBox(dwidctl, *psztext) }
    }
    fn AddSeparator(&self, dwidctl: u32) -> Result<()> {
        unsafe { self.customized()?.AddSeparator(dwidctl) }
    }
    fn AddText(&self, dwidctl: u32, psztext: &PCWSTR) -> Result<()> {
        unsafe { self.customized()?.AddText(dwidctl, *psztext) }
    }
    fn SetControlLabel(&self, dwidctl: u32, pszlabel: &PCWSTR) -> Result<()> {
        unsafe { self.customize()?.SetControlLabel(dwidctl, *pszlabel) }
    }
    fn GetControlState(&self, dwidctl: u32) -> Result<CDCONTROLSTATEF> {
        unsafe { self.customize()?.GetControlState(dwidctl) }
    }
    fn SetControlState(&self, dwidctl: u32, dwstate: CDCONTROLSTATEF) -> Result<()> {
        unsafe { self.customize()?.SetControlState(dwidctl, dwstate) }
    }
    fn GetEditBoxText(&self, dwidctl: u32) -> Result<*mut u16> {
        unsafe { self.customize()?.GetEditBoxText(dwidctl) }
    }
    fn SetEditBoxText(&self, dwidctl: u32, psztext: &PCWSTR) -> Result<()> {
        unsafe { self.customize()?.SetEditBoxText(dwidctl, *psztext) }
    }
    fn GetCheckButtonState(&self, dwidctl: u32) -> Result<BOOL> {
        unsafe { self.customize()?.GetCheckButtonState(dwidctl) }
    }
    fn SetCheckButtonState(&self, dwidctl: u32, bchecked: BOOL) -> Result<()> {
        unsafe {
            self.customize()?
                .SetCheckButtonState(dwidctl, bchecked.as_bool())
        }
    }
    fn AddControlItem(&self, dwidctl: u32, dwiditem: u32, pszlabel: &PCWSTR) -> Result<()> {
        unsafe {
            self.customized()?
                .AddControlItem(dwidctl, dwiditem, *pszlabel)
        }
    }
    fn RemoveControlItem(&self, dwidctl: u32, dwiditem: u32) -> Result<()> {
        unsafe { self.customize()?.RemoveControlItem(dwidctl, dwiditem) }
    }
    fn RemoveAllControlItems(&self, dwidctl: u32) -> Result<()> {
        unsafe { self.customize()?.RemoveAllControlItems(dwidctl) }
    }
    fn GetControlItemState(&self, dwidctl: u32, dwiditem: u32) -> Result<CDCONTROLSTATEF> {
        unsafe { self.customize()?.GetControlItemState(dwidctl, dwiditem) }
    }
    fn SetControlItemState(
        &self,
        dwidctl: u32,
        dwiditem: u32,
        dwstate: CDCONTROLSTATEF,
    ) -> Result<()> {
        unsafe {
            self.customize()?
                .SetControlItemState(dwidctl, dwiditem, dwstate)
        }
    }
    fn GetSelectedControlItem(&self, dwidctl: u32) -> Result<u32> {
        unsafe { self.customize()?.GetSelectedControlItem(dwidctl) }
    }
    fn SetSelectedControlItem(&self, dwidctl: u32, dwiditem: u32) -> Result<()> {
        unsafe { self.customize()?.SetSelectedControlItem(dwidctl, dwiditem) }
    }
    fn StartVisualGroup(&self, dwidctl: u32, pszlabel: &PCWSTR) -> Result<()> {
        unsafe { self.customized()?.StartVisualGroup(dwidctl, *pszlabel) }
    }
    fn EndVisualGroup(&self) -> Result<()> {
        unsafe { self.customize()?.EndVisualGroup() }
    }
    fn MakeProminent(&self, dwidctl: u32) -> Result<()> {
        unsafe { self.customize()?.MakeProminent(dwidctl) }
    }
    fn SetControlItemText(&self, dwidctl: u32, dwiditem: u32, pszlabel: &PCWSTR) -> Result<()> {
        unsafe {
            self.customize()?
                .SetControlItemText(dwidctl, dwiditem, *pszlabel)
        }
    }
}
