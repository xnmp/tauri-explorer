//! explorer-gpui patch: the ghost of an in-app drag outside its window
//! (#2280). The app keeps such a drag (the window holds the mouse capture),
//! and a window's own drawing stops at its edge, so a small layered window
//! carries the image under the pointer. It takes neither clicks nor focus
//! and has no taskbar button.

use std::cell::Cell;

use gpui::{DragImage, PlatformDragImage};
use windows::{
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
    core::w,
};

pub(crate) struct DragImageWindow {
    hwnd: HWND,
    /// The pointer's pixel in the image.
    hotspot: POINT,
    shown: Cell<bool>,
}

impl DragImageWindow {
    /// The image's window, hidden. `None` when it cannot be made: the drag
    /// goes on without one.
    pub(crate) fn new(image: &DragImage) -> Option<Self> {
        let bitmap = crate::outbound_drag::drag_bitmap(image)?;
        // SAFETY: the window is this struct's, destroyed on drop. The
        // system's STATIC class needs no window procedure of ours.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .map(|hwnd| Self {
            hwnd,
            hotspot: POINT {
                x: image.hotspot.x.0,
                y: image.hotspot.y.0,
            },
            shown: Cell::new(false),
        });
        let painted = window.and_then(|window| {
            let size = SIZE {
                cx: image.size.width.0,
                cy: image.size.height.0,
            };
            window.paint(bitmap, size).map(|()| window)
        });
        // SAFETY: the bitmap is ours, and the layered window keeps a copy.
        unsafe {
            let _ = DeleteObject(bitmap.into());
        }
        painted
            .inspect_err(|e| log::warn!("No drag image outside the window: {e}"))
            .ok()
    }

    fn paint(&self, bitmap: HBITMAP, size: SIZE) -> windows::core::Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        // SAFETY: the memory DC and its selection are undone before return;
        // every pointer outlives the call.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let previous = SelectObject(dc, bitmap.into());
            let updated = UpdateLayeredWindow(
                self.hwnd,
                None,
                None,
                Some(&size),
                Some(dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(dc, previous);
            let _ = DeleteDC(dc);
            updated
        }
    }
}

impl PlatformDragImage for DragImageWindow {
    fn follow_pointer(&self, shown: bool) {
        let visibility = if shown { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
        let mut pointer = POINT::default();
        // SAFETY: plain calls on our own window.
        let moved = unsafe {
            GetCursorPos(&mut pointer).and_then(|()| {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    pointer.x - self.hotspot.x,
                    pointer.y - self.hotspot.y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | visibility,
                )
            })
        };
        if moved.is_ok() {
            self.shown.set(shown);
        }
    }

    fn is_shown(&self) -> bool {
        self.shown.get()
    }
}

impl Drop for DragImageWindow {
    fn drop(&mut self) {
        // SAFETY: made by this struct on this thread; GPUI's drags never
        // leave it.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{DevicePixels, point, size};

    #[test]
    fn the_image_follows_the_pointer_and_goes_when_dropped() {
        let (w, h) = (40, 26);
        let image = DragImage {
            size: size(DevicePixels(w), DevicePixels(h)),
            bgra: vec![255u8; (w * h * 4) as usize].into(),
            hotspot: point(DevicePixels(-12), DevicePixels(-12)),
        };
        let window = DragImageWindow::new(&image).expect("a drag image window");
        let hwnd = window.hwnd;
        let visible = || unsafe { IsWindowVisible(hwnd) }.as_bool();
        assert!(!visible(), "hidden until shown");

        window.follow_pointer(true);
        assert!(visible() && window.is_shown());
        let (mut at, mut pointer) = (RECT::default(), POINT::default());
        unsafe {
            GetWindowRect(hwnd, &mut at).unwrap();
            GetCursorPos(&mut pointer).unwrap();
        }
        assert_eq!((at.right - at.left, at.bottom - at.top), (w, h));
        assert_eq!((at.left, at.top), (pointer.x + 12, pointer.y + 12));
        assert_ne!(unsafe { GetForegroundWindow() }, hwnd, "takes no focus");

        window.follow_pointer(false);
        assert!(!visible() && !window.is_shown());
        drop(window);
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool(), "gone");
    }
}
