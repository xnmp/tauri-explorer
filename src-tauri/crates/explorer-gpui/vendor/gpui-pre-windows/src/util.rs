use std::sync::OnceLock;

use gpui_util::ResultExt;
use windows::{
    UI::{
        Color,
        ViewManagement::{UIColorType, UISettings},
    },
    Win32::{
        Foundation::*,
        Graphics::{
            Dwm::*,
            Gdi::{CreateBitmap, DeleteObject},
        },
        UI::WindowsAndMessaging::*,
    },
    core::BOOL,
};

use crate::*;
use gpui::*;

pub(crate) trait HiLoWord {
    fn hiword(&self) -> u16;
    fn loword(&self) -> u16;
    fn signed_hiword(&self) -> i16;
    fn signed_loword(&self) -> i16;
}

impl HiLoWord for WPARAM {
    fn hiword(&self) -> u16 {
        ((self.0 >> 16) & 0xFFFF) as u16
    }

    fn loword(&self) -> u16 {
        (self.0 & 0xFFFF) as u16
    }

    fn signed_hiword(&self) -> i16 {
        ((self.0 >> 16) & 0xFFFF) as i16
    }

    fn signed_loword(&self) -> i16 {
        (self.0 & 0xFFFF) as i16
    }
}

impl HiLoWord for LPARAM {
    fn hiword(&self) -> u16 {
        ((self.0 >> 16) & 0xFFFF) as u16
    }

    fn loword(&self) -> u16 {
        (self.0 & 0xFFFF) as u16
    }

    fn signed_hiword(&self) -> i16 {
        ((self.0 >> 16) & 0xFFFF) as i16
    }

    fn signed_loword(&self) -> i16 {
        (self.0 & 0xFFFF) as i16
    }
}

pub(crate) unsafe fn get_window_long(hwnd: HWND, nindex: WINDOW_LONG_PTR_INDEX) -> isize {
    #[cfg(target_pointer_width = "64")]
    unsafe {
        GetWindowLongPtrW(hwnd, nindex)
    }
    #[cfg(target_pointer_width = "32")]
    unsafe {
        GetWindowLongW(hwnd, nindex) as isize
    }
}

pub(crate) unsafe fn set_window_long(
    hwnd: HWND,
    nindex: WINDOW_LONG_PTR_INDEX,
    dwnewlong: isize,
) -> isize {
    #[cfg(target_pointer_width = "64")]
    unsafe {
        SetWindowLongPtrW(hwnd, nindex, dwnewlong)
    }
    #[cfg(target_pointer_width = "32")]
    unsafe {
        SetWindowLongW(hwnd, nindex, dwnewlong as i32) as isize
    }
}

pub(crate) fn windows_credentials_target_name(url: &str) -> String {
    format!("zed:url={}", url)
}

pub(crate) fn load_cursor(style: CursorStyle) -> Option<HCURSOR> {
    static ARROW: OnceLock<SafeCursor> = OnceLock::new();
    static IBEAM: OnceLock<SafeCursor> = OnceLock::new();
    static CROSS: OnceLock<SafeCursor> = OnceLock::new();
    static HAND: OnceLock<SafeCursor> = OnceLock::new();
    static SIZEWE: OnceLock<SafeCursor> = OnceLock::new();
    static SIZENS: OnceLock<SafeCursor> = OnceLock::new();
    static SIZENWSE: OnceLock<SafeCursor> = OnceLock::new();
    static SIZENESW: OnceLock<SafeCursor> = OnceLock::new();
    static NO: OnceLock<SafeCursor> = OnceLock::new();
    // explorer-gpui patch: `move` is the four-way arrow, as in Chromium and
    // Firefox. Windows has no system zoom or grab cursors, so they are drawn
    // (#2270, #2672).
    static SIZEALL: OnceLock<SafeCursor> = OnceLock::new();
    static ZOOM_IN: OnceLock<Option<SafeCursor>> = OnceLock::new();
    static ZOOM_OUT: OnceLock<Option<SafeCursor>> = OnceLock::new();
    static GRAB: OnceLock<Option<SafeCursor>> = OnceLock::new();
    static GRABBING: OnceLock<Option<SafeCursor>> = OnceLock::new();
    use crate::zoom_cursor::{draw, draw_hand};
    let drawn = match style {
        CursorStyle::ZoomIn => *ZOOM_IN.get_or_init(|| drawn_cursor(|side| draw(side, true))),
        CursorStyle::ZoomOut => *ZOOM_OUT.get_or_init(|| drawn_cursor(|side| draw(side, false))),
        CursorStyle::OpenHand => *GRAB.get_or_init(|| drawn_cursor(|side| draw_hand(side, false))),
        CursorStyle::ClosedHand => {
            *GRABBING.get_or_init(|| drawn_cursor(|side| draw_hand(side, true)))
        }
        _ => None,
    };
    if let Some(cursor) = drawn {
        return Some(*cursor);
    }
    let (lock, name) = match style {
        CursorStyle::IBeam | CursorStyle::IBeamCursorForVerticalLayout => (&IBEAM, IDC_IBEAM),
        CursorStyle::Crosshair => (&CROSS, IDC_CROSS),
        CursorStyle::PointingHand | CursorStyle::DragLink => (&HAND, IDC_HAND),
        CursorStyle::ResizeLeft
        | CursorStyle::ResizeRight
        | CursorStyle::ResizeLeftRight
        | CursorStyle::ResizeColumn => (&SIZEWE, IDC_SIZEWE),
        CursorStyle::ResizeUp
        | CursorStyle::ResizeDown
        | CursorStyle::ResizeUpDown
        | CursorStyle::ResizeRow => (&SIZENS, IDC_SIZENS),
        CursorStyle::ResizeUpLeftDownRight => (&SIZENWSE, IDC_SIZENWSE),
        CursorStyle::ResizeUpRightDownLeft => (&SIZENESW, IDC_SIZENESW),
        CursorStyle::OperationNotAllowed => (&NO, IDC_NO),
        CursorStyle::Move => (&SIZEALL, IDC_SIZEALL),
        _ => (&ARROW, IDC_ARROW),
    };
    Some(
        *(*lock.get_or_init(|| {
            HCURSOR(
                unsafe { LoadImageW(None, name, IMAGE_CURSOR, 0, 0, LR_DEFAULTSIZE | LR_SHARED) }
                    .log_err()
                    .unwrap_or_default()
                    .0,
            )
            .into()
        })),
    )
}

/// explorer-gpui patch (#2270): a cursor drawn at the size of the system's.
/// `None` leaves the arrow.
fn drawn_cursor(draw: impl Fn(u32) -> crate::zoom_cursor::DrawnCursor) -> Option<SafeCursor> {
    // SAFETY: reads a system metric only.
    let side = unsafe { GetSystemMetrics(SM_CXCURSOR) }.max(32);
    let picture = draw(side as u32);
    // The alpha channel is the shape; the mask is required but unused. Its
    // rows are padded to 16 bits.
    let mask_bits = vec![0u8; (side as usize).div_ceil(16) * 2 * side as usize];
    let color = crate::outbound_drag::bgra_bitmap(side, side, &picture.bgra)?;
    // SAFETY: `mask_bits` covers the mask, both bitmaps are live for the
    // call, which copies them, and are ours to delete after it.
    unsafe {
        let mask = CreateBitmap(side, side, 1, 1, Some(mask_bits.as_ptr().cast()));
        let cursor = CreateIconIndirect(&ICONINFO {
            fIcon: false.into(),
            xHotspot: picture.hotspot.0,
            yHotspot: picture.hotspot.1,
            hbmMask: mask,
            hbmColor: color,
        })
        .log_err();
        let _ = DeleteObject(mask.into());
        let _ = DeleteObject(color.into());
        cursor.map(|icon| HCURSOR(icon.0).into())
    }
}

/// This function is used to configure the dark mode for the window built-in title bar.
pub(crate) fn configure_dwm_dark_mode(hwnd: HWND, appearance: WindowAppearance) {
    let dark_mode_enabled: BOOL = match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => true.into(),
        WindowAppearance::Light | WindowAppearance::VibrantLight => false.into(),
    };
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_mode_enabled as *const _ as _,
            std::mem::size_of::<BOOL>() as u32,
        )
        .log_err();
    }
}

#[inline]
pub(crate) fn logical_point(x: f32, y: f32, scale_factor: f32) -> Point<Pixels> {
    Point {
        x: px(x / scale_factor),
        y: px(y / scale_factor),
    }
}

// https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/apply-windows-themes
#[inline]
pub(crate) fn system_appearance() -> Result<WindowAppearance> {
    let ui_settings = UISettings::new()?;
    let foreground_color = ui_settings.GetColorValue(UIColorType::Foreground)?;
    // If the foreground is light, then is_color_light will evaluate to true,
    // meaning Dark mode is enabled.
    if is_color_light(&foreground_color) {
        Ok(WindowAppearance::Dark)
    } else {
        Ok(WindowAppearance::Light)
    }
}

#[inline(always)]
fn is_color_light(color: &Color) -> bool {
    ((5 * color.G as u32) + (2 * color.R as u32) + color.B as u32) > (8 * 128)
}
