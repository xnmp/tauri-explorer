//! Opening the large preview (#2435).

use super::*;

impl WorkspaceView {
    /// Previews the selected entry in a large card over the window, whether
    /// or not the preview pane shows (#2435).
    pub(super) fn open_large_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let preview = self.preview.clone();
        preview.update(cx, |p, _| p.set_modal(true));
        self.sync_preview(cx);
        preview.update(cx, |p, cx| p.set_fullscreen(true, window, cx));
        if !preview.read(cx).is_fullscreen() {
            preview.update(cx, |p, _| p.set_modal(false));
            self.sync_preview(cx);
            self.show_toast(
                crate::domain::toast::ToastKind::Info,
                "Select one file to preview it".into(),
                cx,
            );
        }
    }
}
