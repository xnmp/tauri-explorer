//! Panel resize sizes (`src/lib/domain/resize-size.ts`): the bounds a
//! resizable panel's width keeps, how a drag moves it, and the keyboard
//! steps of its separator. Sizes are design pixels; a drag's delta is window
//! pixels, divided by the zoom (`draggedResizeSize`).

/// A panel's trusted bounds: `0 < min <= default <= max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResizeSize {
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

/// The sidebar (`Sidebar.svelte`: `explorer-sidebar-width`, 180..400, 240).
pub const SIDEBAR: ResizeSize = ResizeSize {
    min: 180.0,
    max: 400.0,
    default: 240.0,
};

/// One arrow key's step (`resizeSizeFromKey`).
pub const KEY_STEP: f32 = 10.0;

/// A separator key (`resizeSizeFromKey`, horizontal axis).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeKey {
    Left,
    Right,
    Home,
    End,
}

impl ResizeKey {
    /// GPUI's key name, or `None` for a key the separator leaves alone.
    pub fn from_key(key: &str) -> Option<ResizeKey> {
        match key {
            "left" => Some(ResizeKey::Left),
            "right" => Some(ResizeKey::Right),
            "home" => Some(ResizeKey::Home),
            "end" => Some(ResizeKey::End),
            _ => None,
        }
    }
}

impl ResizeSize {
    fn bound(&self, value: f32) -> f32 {
        value.clamp(self.min, self.max)
    }

    /// A stored size within bounds; the default for a non-finite one
    /// (`clampResizeSize`).
    pub fn clamp(&self, value: f32) -> f32 {
        self.bound(if value.is_finite() {
            value
        } else {
            self.default
        })
    }

    /// The size a drag reached: `initial` plus the pointer's travel in
    /// window pixels over `scale` (`draggedResizeSize`). A junk delta or
    /// scale keeps `initial`.
    pub fn dragged(&self, initial: f32, delta: f32, scale: f32) -> f32 {
        if !delta.is_finite() || !scale.is_finite() || scale <= 0.0 {
            return initial;
        }
        self.bound(initial + delta / scale)
    }

    /// The size after a separator key: arrows step by [`KEY_STEP`], Home
    /// and End jump to the bounds.
    pub fn after_key(&self, value: f32, key: ResizeKey) -> f32 {
        match key {
            ResizeKey::Home => self.min,
            ResizeKey::End => self.max,
            ResizeKey::Left => self.bound(value - KEY_STEP),
            ResizeKey::Right => self.bound(value + KEY_STEP),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_sizes_clamp_and_junk_takes_the_default() {
        assert_eq!(SIDEBAR.clamp(5.0), 180.0);
        assert_eq!(SIDEBAR.clamp(1e9), 400.0);
        assert_eq!(SIDEBAR.clamp(f32::NAN), 240.0);
        assert_eq!(SIDEBAR.clamp(f32::INFINITY), 240.0);
        assert_eq!(SIDEBAR.clamp(300.0), 300.0);
    }

    #[test]
    fn a_drag_follows_the_pointer_in_design_pixels() {
        // 60 window pixels at 150% zoom are 40 design pixels.
        assert_eq!(SIDEBAR.dragged(240.0, 60.0, 1.5), 280.0);
        assert_eq!(SIDEBAR.dragged(240.0, -1000.0, 1.0), 180.0);
        assert_eq!(SIDEBAR.dragged(240.0, 1000.0, 1.0), 400.0);
    }

    #[test]
    fn a_junk_drag_keeps_the_size() {
        assert_eq!(SIDEBAR.dragged(250.0, f32::NAN, 1.0), 250.0);
        assert_eq!(SIDEBAR.dragged(250.0, 10.0, 0.0), 250.0);
        assert_eq!(SIDEBAR.dragged(250.0, 10.0, -1.0), 250.0);
        assert_eq!(SIDEBAR.dragged(250.0, 10.0, f32::INFINITY), 250.0);
    }

    #[test]
    fn keys_step_and_jump_within_bounds() {
        assert_eq!(SIDEBAR.after_key(240.0, ResizeKey::Right), 250.0);
        assert_eq!(SIDEBAR.after_key(240.0, ResizeKey::Left), 230.0);
        assert_eq!(SIDEBAR.after_key(185.0, ResizeKey::Left), 180.0);
        assert_eq!(SIDEBAR.after_key(395.0, ResizeKey::Right), 400.0);
        assert_eq!(SIDEBAR.after_key(240.0, ResizeKey::Home), 180.0);
        assert_eq!(SIDEBAR.after_key(240.0, ResizeKey::End), 400.0);
        assert_eq!(ResizeKey::from_key("right"), Some(ResizeKey::Right));
        assert_eq!(ResizeKey::from_key("up"), None);
    }
}
