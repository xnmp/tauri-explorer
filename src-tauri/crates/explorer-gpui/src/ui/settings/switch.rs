//! The on/off switch, in the sizes it is drawn.

use super::*;

/// `SettingToggle.svelte`: a 44×24 switch; off is the secondary control
/// fill with an 18px secondary-text knob at the left, on is accent with an
/// on-accent knob at the right. A flip slides the knob the 20px and blends
/// the track's fill and stroke over `--transition-fast`; the knob's colour
/// changes at once (only its `transform` transitions).
pub(crate) fn toggle(id: SharedString, on: bool, tk: &Tokens) -> Stateful<Div> {
    switch(id, on, (44., 24., 18.), tk)
}

/// `.settings-switch` (`settings-form.css`): the language-model form's
/// switch, the same paint as [`toggle`] at 40x22 with a 16px knob.
pub(crate) fn form_switch(id: SharedString, on: bool, tk: &Tokens) -> Stateful<Div> {
    switch(id, on, (40., 22., 16.), tk)
}

/// The palette's, small enough for its rows.
pub(crate) fn small_switch(id: SharedString, on: bool, tk: &Tokens) -> Stateful<Div> {
    // With no setting's row round it, the track's edge must show by itself.
    switch_edged(id, on, (28., 16., 10.), tk.t.text_tertiary, tk)
}

/// A switch `(width, height, knob)` in design px, its knob 3px in from
/// the edge (2px inside the 1px border), travelling the rest.
fn switch(id: SharedString, on: bool, size: (f32, f32, f32), tk: &Tokens) -> Stateful<Div> {
    switch_edged(id, on, size, toggle_colors(false, &tk.t).1, tk)
}

/// [`switch`], its track edged in `off_stroke` while off.
fn switch_edged(
    id: SharedString,
    on: bool,
    (w, h, k): (f32, f32, f32),
    off_stroke: crate::domain::theme::Rgba,
    tk: &Tokens,
) -> Stateful<Div> {
    let knob = SharedString::from(format!("{id}-knob"));
    let (off_fill, ..) = toggle_colors(false, &tk.t);
    let (on_fill, on_stroke, _) = toggle_colors(true, &tk.t);
    let blend =
        |on: crate::domain::theme::Rgba, off, t: f32| crate::ui::theme::hsla(on.mix(off, t * 100.));
    let travel = tk.px(w - 6. - k);
    div()
        .id(id)
        .relative()
        .flex_none()
        .w(tk.px(w))
        .h(tk.px(h))
        .flex()
        .items_center()
        .px(tk.px(3.))
        .cursor_pointer()
        .child(crate::ui::motion::transition(
            div()
                .absolute()
                .inset_0()
                .rounded(tk.radius(h / 2.))
                .border_1(),
            "toggle-track",
            on,
            move |track, t| {
                track
                    .bg(blend(on_fill, off_fill, t))
                    .border_color(blend(on_stroke, off_stroke, t))
            },
        ))
        .child(crate::ui::motion::transition(
            div()
                .id(knob)
                .test_support()
                .size(tk.px(k))
                .rounded_full()
                .bg(crate::ui::theme::hsla(toggle_colors(on, &tk.t).2)),
            "toggle-knob",
            on,
            move |knob, t| knob.ml(travel * t),
        ))
}
