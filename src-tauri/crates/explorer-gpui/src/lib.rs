//! Native GPUI shell for tauri-explorer (#2022, ADR 0032).
//!
//! Layers: `domain` (pure rules ported from `src/lib/domain`), `model`
//! (stateful, GPUI-free, unit tested), `ui` (GPUI views that render the model
//! and translate input into model calls).

pub mod domain;
pub mod model;
pub mod ui;
