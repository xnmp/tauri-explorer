//! The AI built-in plugins (ADR 0033): AI Rename and AI Organize, as
//! contributions to the shared `AI ›` submenu and the palette, over the
//! host text service, and AI Columns (`columns`), over its folder agent.
//! Their dialog is `suggest`; the Language models settings are
//! `language_models`.

pub mod columns;
pub mod language_models;
pub mod suggest;

use std::rc::Rc;

use crate::domain::contributions::{Applies, MenuGroup, Registry};
use crate::ui::plugins::{command, menu_action, Handler, Invocation};
use suggest::Purpose;

/// Opens the suggestion dialog for the invocation's single file.
fn open(purpose: fn(String) -> Purpose) -> Handler {
    Rc::new(move |inv: &Invocation, window, cx| {
        let file = match inv.selection.as_slice() {
            [(path, false)] => path.clone(),
            _ => return Err("Select a single file first".into()),
        };
        let workspace = inv
            .workspace
            .upgrade()
            .ok_or_else(|| "The window closed".to_string())?;
        workspace.update(cx, |ws, cx| ws.open_ai_suggest(purpose(file), window, cx));
        Ok(())
    })
}

pub fn activate_rename(r: &mut Registry<Handler>, owner: &str) {
    let handler = open(Purpose::Rename);
    let _ = r.register(menu_action(
        owner,
        "ai-rename.suggest",
        "Suggest rename…",
        MenuGroup::Ai,
        Applies::OneFile,
        handler.clone(),
    ));
    let _ = r.register(command(
        owner,
        "ai-rename.command",
        "AI: Suggest Rename…",
        handler,
    ));
}

pub fn activate_organize(r: &mut Registry<Handler>, owner: &str) {
    let handler = open(Purpose::Organize);
    let _ = r.register(menu_action(
        owner,
        "ai-organize.suggest",
        "Suggest destination…",
        MenuGroup::Ai,
        Applies::OneFile,
        handler.clone(),
    ));
    let _ = r.register(command(
        owner,
        "ai-organize.command",
        "AI: Suggest Destination…",
        handler,
    ));
}
