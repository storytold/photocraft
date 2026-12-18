//! The Brush Name dialog uses the rendered selection's sampled tip for its preview.

use std::hash::{Hash, Hasher};

use craft::ui::contract::{Show as _, ShowContainer as _};
use craft::ui::display::{Picture, PictureSize, Text};
use craft::ui::layout_components::Stack;
use craft::ui::list::ThumbSize;
use craft::ui::runtime::env::Env;
use egui::{Color32, ColorImage};

use crate::PhotocraftApp;

pub(super) const COMMAND: &str = "edit.defineBrushPreset";
const PREVIEW_SIDE: u32 = 64;

/// The larger side is read from the trimmed tip before bounding its preview.
fn thumbnail(app: &PhotocraftApp) -> Option<(ColorImage, u32)> {
    let brush = photocraft_engine::brush_cmds::sample_selection_brush(&app.session).ok()?;
    let tip = brush.tip.bitmap()?;
    let size = tip.width.max(tip.height);
    let reduced = tip.preview(PREVIEW_SIDE);
    let (width, height) = (reduced.width as usize, reduced.height as usize);
    let edge = width.max(height);
    // The preview's black background and white paint represent zero and full tip density.
    let mut image = ColorImage::filled([edge, edge], Color32::BLACK);
    let (left, top) = ((edge - width) / 2, (edge - height) / 2);
    for (y, row) in reduced.data.chunks_exact(width).enumerate() {
        let start = (top + y) * edge + left;
        for (pixel, &density) in image.pixels[start..start + width].iter_mut().zip(row) {
            *pixel = Color32::from_gray(((u32::from(density) + 128) / 257) as u8);
        }
    }
    Some((image, size))
}

/// The preview image, tip size and texture key sampled once for the hosted name form.
pub(super) struct Preview(Option<(ColorImage, u32, u64)>);

impl Preview {
    pub(super) fn new(app: &PhotocraftApp) -> Self {
        Self(thumbnail(app).map(|(image, size)| {
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            image.size.hash(&mut hash);
            image.pixels.hash(&mut hash);
            (image, size, hash.finish())
        }))
    }

    pub(super) fn show(&self, ui: &mut egui::Ui) {
        Stack::new().show(ui, |ui, _| {
            if let Some((image, size, key)) = &self.0 {
                Picture::new(tl!("Brush tip preview"), *key, &|| image.clone()).extent(PictureSize::Thumb(ThumbSize::Large)).checker(false).show(ui);
                Text::new(Env::of(ui).units().number_ungrouped(f64::from(*size), 0..=0)).show(ui);
            } else {
                Text::new(tl!("Brush tip preview unavailable")).show(ui);
            }
        });
    }
}

#[cfg(test)]
#[path = "../define_brush_dialog_tests.rs"]
mod define_brush_dialog_tests;
