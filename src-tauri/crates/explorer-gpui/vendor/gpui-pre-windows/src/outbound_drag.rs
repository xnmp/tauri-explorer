//! explorer-gpui patch: an outbound OS file drag on Windows (AUD-5b).
//!
//! `DoDragDrop` is modal and pumps this thread's messages, so it must never
//! run inside GPUI's input callback (the `App` is borrowed there and a
//! dispatched foreground task would re-borrow it). The window posts
//! `WM_GPUI_START_OUTBOUND_DRAG` instead and the drag runs from the message
//! loop, where the window procedure re-enters freely. Mirrors the Tauri app's
//! vendored `drag` crate: a shell data object whose `CF_HDROP` is ours, UNC
//! paths through `SHCreateItemFromParsingName` (never an unwrap), mixed
//! separators normalised, copy|move|link allowed, default cursors.

use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use gpui::DragImage;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            Com::*,
            Memory::*,
            Ole::*,
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, VK_LBUTTON},
            Shell::*,
        },
    },
    core::*,
};

const DROPFILES_HEADER: usize = 20;
const MAX_PATH: usize = 260;

/// A path as the shell wants it: backslashes, no `\\?\` prefix unless the
/// path is too long without it (`\\?\UNC\s\x` becomes `\\s\x`).
pub(crate) fn shell_path(path: &Path) -> Vec<u16> {
    let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let verbatim = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    for u in &mut units {
        if *u == u16::from(b'/') {
            *u = u16::from(b'\\');
        }
    }
    let unc = verbatim(r"\\?\UNC\");
    let drive = verbatim(r"\\?\");
    if units.starts_with(&unc) {
        let mut short = verbatim(r"\\");
        short.extend_from_slice(&units[unc.len()..]);
        if short.len() < MAX_PATH {
            return short;
        }
    } else if units.starts_with(&drive) && units.get(drive.len() + 1) == Some(&u16::from(b':')) {
        let short = &units[drive.len()..];
        if short.len() < MAX_PATH {
            return short.to_vec();
        }
    }
    units
}

/// The `CF_HDROP` payload: a `DROPFILES` header (wide) then every path
/// NUL-terminated, then one more NUL.
pub(crate) fn drop_files(paths: &[PathBuf]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(DROPFILES_HEADER + 2);
    bytes.extend_from_slice(&(DROPFILES_HEADER as u32).to_le_bytes()); // pFiles
    bytes.extend_from_slice(&[0; 12]); // pt.x, pt.y, fNC
    bytes.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for path in paths {
        for unit in shell_path(path).into_iter().chain([0]) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// What the drop target did with the drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragOutcome {
    Copied,
    Moved,
    Linked,
    /// Escape, or released over a target that took nothing.
    Cancelled,
}

pub(crate) fn outcome(result: HRESULT, effect: DROPEFFECT) -> DragOutcome {
    if result != DRAGDROP_S_DROP {
        DragOutcome::Cancelled
    } else if effect.0 & DROPEFFECT_MOVE.0 != 0 {
        DragOutcome::Moved
    } else if effect.0 & DROPEFFECT_LINK.0 != 0 {
        DragOutcome::Linked
    } else if effect.0 & DROPEFFECT_COPY.0 != 0 {
        DragOutcome::Copied
    } else {
        DragOutcome::Cancelled
    }
}

/// `IDropSource::QueryContinueDrag`: Escape cancels, releasing the left
/// button drops.
pub(crate) fn continue_drag(escape: bool, left_down: bool) -> HRESULT {
    if escape {
        DRAGDROP_S_CANCEL
    } else if !left_down {
        DRAGDROP_S_DROP
    } else {
        S_OK
    }
}

/// Straight-alpha BGRA to the premultiplied alpha a shell drag image wants.
pub(crate) fn premultiply(bgra: &[u8]) -> Vec<u8> {
    bgra.chunks_exact(4)
        .flat_map(|p| {
            let a = u32::from(p[3]);
            let m = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
            [m(p[0]), m(p[1]), m(p[2]), p[3]]
        })
        .collect()
}

#[implement(IDropSource)]
struct DropSource;

#[allow(non_snake_case)]
impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, fescapepressed: BOOL, grfkeystate: MODIFIERKEYS_FLAGS) -> HRESULT {
        continue_drag(fescapepressed.as_bool(), (grfkeystate & MK_LBUTTON).0 != 0)
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

fn hdrop_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// The shell's data object (so drops see the shell formats) with our own
/// `CF_HDROP`, which also carries UNC paths the shell array cannot parse.
#[implement(IDataObject)]
struct DataObject {
    hdrop: Vec<u8>,
    inner: IDataObject,
}

impl DataObject {
    fn is_hdrop(format: *const FORMATETC) -> bool {
        // SAFETY: COM passes a valid FORMATETC or null.
        unsafe { format.as_ref() }.is_some_and(|f| {
            f.cfFormat == CF_HDROP.0
                && f.tymed & TYMED_HGLOBAL.0 as u32 != 0
                && f.dwAspect == DVASPECT_CONTENT.0
        })
    }

    fn hdrop_global(&self) -> Result<HGLOBAL> {
        // SAFETY: the allocation is locked, filled and unlocked here; the
        // receiver owns (and frees) the handle through the STGMEDIUM.
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, self.hdrop.len())?;
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                let _ = GlobalFree(Some(handle));
                return Err(Error::from_hresult(E_OUTOFMEMORY));
            }
            std::ptr::copy_nonoverlapping(self.hdrop.as_ptr(), ptr.cast(), self.hdrop.len());
            let _ = GlobalUnlock(handle);
            Ok(handle)
        }
    }
}

#[allow(non_snake_case)]
impl IDataObject_Impl for DataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> Result<STGMEDIUM> {
        if DataObject::is_hdrop(pformatetcin) {
            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 {
                    hGlobal: self.hdrop_global()?,
                },
                pUnkForRelease: std::mem::ManuallyDrop::new(None),
            })
        } else {
            unsafe { self.inner.GetData(pformatetcin) }
        }
    }

    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(Error::from_hresult(DV_E_FORMATETC))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        if DataObject::is_hdrop(pformatetc) {
            S_OK
        } else {
            unsafe { self.inner.QueryGetData(pformatetc) }
        }
    }

    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        // SAFETY: COM passes a writable FORMATETC.
        unsafe { (*out).ptd = std::ptr::null_mut() };
        E_NOTIMPL
    }

    fn SetData(
        &self,
        pformatetc: *const FORMATETC,
        pmedium: *const STGMEDIUM,
        frelease: BOOL,
    ) -> Result<()> {
        // The drag-image helper stores its formats here.
        unsafe { self.inner.SetData(pformatetc, pmedium, frelease.into()) }
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> Result<IEnumFORMATETC> {
        if dwdirection == DATADIR_GET.0 as u32 {
            unsafe { SHCreateStdEnumFmtEtc(&[hdrop_format()]) }
        } else {
            Err(Error::from_hresult(E_NOTIMPL))
        }
    }

    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> {
        Err(Error::from_hresult(OLE_E_ADVISENOTSUPPORTED))
    }

    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(Error::from_hresult(OLE_E_ADVISENOTSUPPORTED))
    }

    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(Error::from_hresult(OLE_E_ADVISENOTSUPPORTED))
    }
}

/// `ILCreateFromPathW` only knows filesystem paths; the parsing-name route
/// also resolves UNC. An unparseable path is skipped, never unwrapped.
fn item_id(path: &Path) -> Option<*mut Common::ITEMIDLIST> {
    let mut wide = shell_path(path);
    wide.push(0);
    // SAFETY: `wide` is NUL-terminated and outlives both calls.
    unsafe {
        let id = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
        if !id.is_null() {
            return Some(id);
        }
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let id = SHGetIDListFromObject(&item).ok()?;
        (!id.is_null()).then_some(id)
    }
}

fn data_object(paths: &[PathBuf]) -> Option<IDataObject> {
    // SAFETY: the id lists are shell allocations freed after the array
    // copies them.
    let inner = unsafe {
        let ids: Vec<*mut Common::ITEMIDLIST> = paths.iter().filter_map(|p| item_id(p)).collect();
        let const_ids: Vec<*const Common::ITEMIDLIST> =
            ids.iter().map(|id| id.cast_const()).collect();
        let shell = (!const_ids.is_empty())
            .then(|| SHCreateShellItemArrayFromIDLists(&const_ids).ok())
            .flatten()
            .and_then(|array| {
                array
                    .BindToHandler::<_, IDataObject>(None, &BHID_DataObject)
                    .ok()
            });
        for id in ids {
            ILFree(Some(id));
        }
        match shell {
            Some(shell) => shell,
            None => SHCreateDataObject(None, None, None::<&IDataObject>).ok()?,
        }
    };
    Some(
        DataObject {
            hdrop: drop_files(paths),
            inner,
        }
        .into(),
    )
}

/// An HBITMAP of the ghost, for the shell's drag-image helper or a layered
/// window.
pub(crate) fn drag_bitmap(image: &DragImage) -> Option<HBITMAP> {
    if !image.is_valid() {
        return None;
    }
    let (w, h) = (image.size.width.0, image.size.height.0);
    bgra_bitmap(w, h, &premultiply(&image.bgra))
}

/// A top-down 32-bit HBITMAP of `pixels`, `w * h` BGRA.
pub(crate) fn bgra_bitmap(w: i32, h: i32, pixels: &[u8]) -> Option<HBITMAP> {
    if pixels.len() != w as usize * h as usize * 4 {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: the DIB section owns `w * h * 4` bytes, which `pixels` matches.
    unsafe {
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(bitmap.into());
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
        Some(bitmap)
    }
}

fn set_drag_image(data: &IDataObject, image: &DragImage) {
    let Some(bitmap) = drag_bitmap(image) else {
        return;
    };
    let shell_image = SHDRAGIMAGE {
        sizeDragImage: SIZE {
            cx: image.size.width.0,
            cy: image.size.height.0,
        },
        ptOffset: POINT {
            x: image.hotspot.x.0,
            y: image.hotspot.y.0,
        },
        hbmpDragImage: bitmap,
        crColorKey: COLORREF(0xFFFF_FFFF),
    };
    // SAFETY: on success the helper owns the bitmap; otherwise it is ours.
    unsafe {
        let helper: Result<IDragSourceHelper> =
            CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER);
        let set = helper.and_then(|h| h.InitializeFromBitmap(&shell_image, data));
        if set.is_err() {
            let _ = DeleteObject(bitmap.into());
        }
    }
}

/// Runs the modal drag; returns when the button is released or Escape ends it.
/// `None` when no data object could be built (nothing started).
pub(crate) fn run(paths: &[PathBuf], image: Option<&DragImage>) -> Option<DragOutcome> {
    // Released before this posted message ran: no drag, so nothing drops
    // under the pointer by surprise.
    // SAFETY: reads the async key state only.
    if unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } >= 0 {
        return None;
    }
    let data = data_object(paths)?;
    if let Some(image) = image {
        set_drag_image(&data, image);
    }
    let source: IDropSource = DropSource.into();
    let mut effect = DROPEFFECT_NONE;
    // SAFETY: OLE is initialised on this thread by the platform; the capture
    // the click took must go before OLE takes its own.
    let result = unsafe {
        let _ = ReleaseCapture();
        DoDragDrop(
            &data,
            &source,
            // Copy only, as the Tauri app's `drag::Options::default()`
            // (`DragMode::Copy`): a target's default must never move the
            // user's files.
            DROPEFFECT_COPY,
            &mut effect,
        )
    };
    Some(outcome(result, effect))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn units(bytes: &[u8]) -> Vec<u16> {
        bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect()
    }

    #[test]
    fn drop_files_lists_every_path_then_a_double_nul() {
        let bytes = drop_files(&[PathBuf::from(r"C:\a\b.txt"), PathBuf::from(r"C:\c")]);
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), 20);
        assert_eq!(
            u32::from_le_bytes(bytes[16..20].try_into().unwrap()),
            1,
            "wide"
        );
        let body = units(&bytes[20..]);
        let mut want = wide(r"C:\a\b.txt");
        want.push(0);
        want.extend(wide(r"C:\c"));
        want.extend([0, 0]);
        assert_eq!(body, want);
    }

    #[test]
    fn drop_files_of_nothing_is_an_empty_list() {
        let bytes = drop_files(&[]);
        assert_eq!(units(&bytes[20..]), vec![0]);
    }

    #[test]
    fn unc_paths_stay_unc_and_a_verbatim_unc_prefix_is_dropped() {
        assert_eq!(
            shell_path(Path::new(r"\\wsl.localhost\Ubuntu\home\a b")),
            wide(r"\\wsl.localhost\Ubuntu\home\a b")
        );
        assert_eq!(
            shell_path(Path::new(r"\\?\UNC\srv\share\f.txt")),
            wide(r"\\srv\share\f.txt")
        );
    }

    #[test]
    fn verbatim_drive_paths_lose_the_prefix_but_long_ones_keep_it() {
        assert_eq!(
            shell_path(Path::new(r"\\?\C:\x\y.txt")),
            wide(r"C:\x\y.txt")
        );
        let long = format!(r"\\?\C:\{}\f.txt", "d".repeat(300));
        assert_eq!(shell_path(Path::new(&long)), wide(&long));
        let long_unc = format!(r"\\?\UNC\srv\{}\f.txt", "d".repeat(300));
        assert_eq!(shell_path(Path::new(&long_unc)), wide(&long_unc));
    }

    #[test]
    fn mixed_separators_become_backslashes() {
        assert_eq!(
            shell_path(Path::new("C:\\Users/me/Downloads\\f.txt")),
            wide(r"C:\Users\me\Downloads\f.txt")
        );
    }

    #[test]
    fn non_ascii_and_unpaired_surrogates_survive_the_round_trip() {
        let mut raw = wide("C:\\caf\u{e9}\\\u{1F4C1}");
        raw.push(0xD800); // unpaired: a legal Windows file name
        let path = PathBuf::from(OsString::from_wide(&raw));
        let bytes = drop_files(&[path]);
        let mut want = raw;
        want.extend([0, 0]);
        assert_eq!(units(&bytes[20..]), want);
    }

    #[test]
    fn a_drop_reports_the_effect_the_target_took() {
        assert_eq!(
            outcome(DRAGDROP_S_DROP, DROPEFFECT_COPY),
            DragOutcome::Copied
        );
        assert_eq!(
            outcome(DRAGDROP_S_DROP, DROPEFFECT_MOVE),
            DragOutcome::Moved
        );
        assert_eq!(
            outcome(DRAGDROP_S_DROP, DROPEFFECT_LINK),
            DragOutcome::Linked
        );
    }

    #[test]
    fn a_cancel_or_a_refused_drop_is_cancelled() {
        assert_eq!(
            outcome(DRAGDROP_S_CANCEL, DROPEFFECT_COPY),
            DragOutcome::Cancelled
        );
        assert_eq!(
            outcome(DRAGDROP_S_DROP, DROPEFFECT_NONE),
            DragOutcome::Cancelled
        );
        assert_eq!(outcome(E_FAIL, DROPEFFECT_NONE), DragOutcome::Cancelled);
    }

    #[test]
    fn escape_cancels_release_drops_and_a_held_button_continues() {
        assert_eq!(continue_drag(true, true), DRAGDROP_S_CANCEL);
        assert_eq!(continue_drag(false, false), DRAGDROP_S_DROP);
        assert_eq!(continue_drag(false, true), S_OK);
    }

    #[test]
    fn premultiply_scales_colour_by_alpha() {
        assert_eq!(
            premultiply(&[200, 100, 50, 0, 200, 100, 50, 255, 255, 255, 255, 128]),
            vec![0, 0, 0, 0, 200, 100, 50, 255, 128, 128, 128, 128]
        );
    }
}
