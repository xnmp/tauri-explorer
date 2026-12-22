//! A popup opened from a dialog is painted over the dialog, whatever draw
//! priority either asks for. A plugin dialog (2) used to cover the lists of
//! its own dropdowns (1); clicks still reached them, so only paint order
//! shows the fault.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{
    canvas, deferred, div, px, Context, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, Window,
};

type Painted = Rc<RefCell<Vec<&'static str>>>;

struct Layers(Painted);

impl Layers {
    fn mark(&self, name: &'static str) -> impl IntoElement {
        let painted = self.0.clone();
        canvas(
            |_, _, _| {},
            move |_, _, _, _| painted.borrow_mut().push(name),
        )
        .size(px(10.))
    }
}

impl Render for Layers {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.borrow_mut().clear();
        div()
            .size_full()
            .child(deferred(self.mark("confirmation")).with_priority(3))
            .child(
                deferred(
                    div()
                        .child(self.mark("dialog"))
                        .child(deferred(self.mark("list")).with_priority(1)),
                )
                .with_priority(2),
            )
            .child(deferred(self.mark("menu")).with_priority(1))
    }
}

#[gpui_kit::test]
fn a_popup_is_painted_over_the_dialog_that_opened_it(cx: &mut TestAppContext) {
    let painted = Painted::default();
    cx.add_window({
        let painted = painted.clone();
        move |_, _| Layers(painted)
    });
    cx.run_until_parked();
    assert_eq!(
        *painted.borrow(),
        ["menu", "dialog", "list", "confirmation"]
    );
}
