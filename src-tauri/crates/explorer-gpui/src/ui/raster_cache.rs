//! Pictures the shell rasterises itself (gradients, seams, cutouts), kept per
//! window and dropped from the window's atlas when replaced.

use std::cell::RefCell;
use std::sync::Arc;

use gpui_kit::*;

/// (window id, slot, key, image), the most recently used last.
type Entry<K> = (u64, &'static str, K, Arc<RenderImage>);

pub struct RasterCache<K>(RefCell<Vec<Entry<K>>>);

impl<K> Default for RasterCache<K> {
    fn default() -> Self {
        Self(RefCell::new(Vec::new()))
    }
}

impl<K: PartialEq> RasterCache<K> {
    /// The window's raster for `slot`, built (width, height, RGBA) only when
    /// `key` is not among the `keep` it used last.
    pub fn get(
        &self,
        window: &mut Window,
        slot: &'static str,
        key: K,
        keep: usize,
        build: impl FnOnce() -> Option<(u32, u32, Vec<u8>)>,
    ) -> Option<Arc<RenderImage>> {
        let id = window.window_handle().window_id().as_u64();
        let hit = {
            let mut entries = self.0.borrow_mut();
            let at = entries
                .iter()
                .position(|(w, s, k, _)| (*w, *s) == (id, slot) && *k == key);
            at.map(|at| {
                entries[at..].rotate_left(1);
                entries[entries.len() - 1].3.clone()
            })
        };
        if hit.is_some() {
            return hit;
        }
        let (w, h, rgba) = build()?;
        let image = render_image(w, h, rgba)?;
        let evicted = {
            let mut entries = self.0.borrow_mut();
            entries.push((id, slot, key, image.clone()));
            let mut kept =
                (0..entries.len()).filter(|&i| (entries[i].0, entries[i].1) == (id, slot));
            let oldest = kept.next()?;
            (kept.count() >= keep).then(|| entries.remove(oldest).3)
        };
        if let Some(old) = evicted {
            let _ = window.drop_image(old);
        }
        Some(image)
    }

    /// Forgets a closed window's rasters.
    pub fn forget_window(&self, id: u64) {
        self.0.borrow_mut().retain(|(w, ..)| *w != id);
    }
}

fn render_image(width: u32, height: u32, rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 {
        return None;
    }
    let mut bgra = rgba;
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let buffer = image::ImageBuffer::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}
