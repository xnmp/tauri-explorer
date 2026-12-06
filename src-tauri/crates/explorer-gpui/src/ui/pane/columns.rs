//! The Details header's column menu (`DetailsView.svelte`): a right-click
//! on the header opens it at the pointer, kept inside the window; each item
//! toggles one optional column for every pane and closes the menu.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::PaneView;
use crate::domain::details_columns::OptionalColumn;
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;

impl PaneView {
    pub(super) fn open_column_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.column_menu = Some(at);
        cx.notify();
    }

    fn close_column_menu(&mut self, cx: &mut Context<Self>) {
        if self.column_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_column_menu(
        &self,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let at = self.column_menu?;
        let visibility = AppState::get(cx).settings.column_visibility;
        let surface = tk.c(|t| t.acrylic.over(t.background));
        let hover = tk.c(|t| t.hover.over(t.acrylic.over(t.background)));
        let flyout = BoxShadow {
            color: hsla(0., 0., 0., if tk.t.dark { 0.4 } else { 0.14 }),
            offset: point(px(0.), tk.px(8.)),
            blur_radius: tk.px(16.),
            spread_radius: px(0.),
            inset: false,
        };
        // `.column-menu`: 4px padding, 12px radius, at least 160px; items
        // 6px/10px with a 16px accent check column, 14px text.
        let menu = div()
            .id("column-menu")
            .test_support()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_column_menu(cx)))
            .flex()
            .flex_col()
            .min_w(tk.px(160.))
            .p(tk.px(4.))
            .rounded(tk.px(12.))
            .bg(surface)
            .border_1()
            .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
            .shadow(vec![flyout])
            .font_family(crate::ui::theme::UI_FONT)
            .text_size(tk.px(14.))
            .line_height(relative(1.2))
            .text_color(tk.c(|t| t.text_primary))
            .children(OptionalColumn::ALL.into_iter().map(|column| {
                let label = column.label();
                div()
                    .id(SharedString::from(format!("column-menu-{label}")))
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(tk.px(8.))
                    .w_full()
                    .px(tk.px(10.))
                    .py(tk.px(6.))
                    .rounded(tk.px(8.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(
                        div()
                            .w(tk.px(16.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .text_size(tk.px(12.))
                            .text_color(tk.c(|t| t.accent))
                            .when(visibility.shows(column), |d| d.child("✓".test_text("✓"))),
                    )
                    .child(label.test_text(label))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        AppState::update_settings(cx, |s| {
                            s.column_visibility = s.column_visibility.toggled(column)
                        });
                        this.close_column_menu(cx);
                    }))
            }));
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
