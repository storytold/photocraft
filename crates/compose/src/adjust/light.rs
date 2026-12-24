//! Light (#6543): Exposure, Contrast, Highlights, Shadows, Whites and Blacks of an 8 or 16-bit RGB
//! document, by `craft_develop::image_tone`.
//!
//! Contrast, raised Whites and lowered Blacks follow the tones of the whole image, Highlights and
//! Shadows those around each pixel. No tile holds these, so the compositor measures each Light layer's whole input
//! once for a render ([`LightImage`]), as it does for Dehaze's haze colour, and resolves the settings
//! for it ([`LightTone`]); every tile then uses the same.

use std::sync::Arc;

use craft_develop::image_tone::{ImageCopy, ImageTone, ToneControls};
use photocraft_doc::Adjustment;
use photocraft_geom::Rect;

use crate::Buffer;

/// The settings of a Light adjustment; none for another kind.
pub fn controls(adj: &Adjustment) -> Option<ToneControls> {
    let Adjustment::Light { exposure, contrast, highlights, shadows, whites, blacks } = *adj else { return None };
    let mut c = ToneControls::default();
    c.exposure = exposure;
    c.contrast = contrast;
    c.highlights = highlights;
    c.shadows = shadows;
    c.whites = whites;
    c.blacks = blacks;
    Some(c)
}

/// The image a Light layer reads, measured. It does not depend on the layer's settings.
#[derive(Clone)]
pub struct LightImage {
    copy: Arc<ImageCopy>,
    /// The document pixel of the image's top left corner.
    origin: [i32; 2],
}

impl LightImage {
    /// `buf` as the whole image; none when it is empty.
    pub fn new(buf: &Buffer) -> Option<Self> {
        let copy = ImageCopy::new(&buf.px, buf.rect.width() as usize, buf.rect.height() as usize)?;
        Some(Self { copy: Arc::new(copy), origin: [buf.rect.x0, buf.rect.y0] })
    }

    /// This image, measured on a reduced copy of the document, as the image that covers `area` at
    /// full size.
    pub(crate) fn of_larger(self, area: Rect) -> Self {
        let copy = ImageCopy::clone(&self.copy).of_larger(area.width() as usize, area.height() as usize);
        Self { copy: Arc::new(copy), origin: [area.x0, area.y0] }
    }
}

/// A Light layer's settings resolved for its image.
pub struct LightTone {
    tone: ImageTone,
    origin: [i32; 2],
}

impl LightTone {
    /// `controls` for `image`. Without one, the settings that follow the image do nothing.
    pub fn new(controls: &ToneControls, image: Option<&LightImage>) -> Self {
        Self { tone: ImageTone::new(controls, image.map(|i| &*i.copy)), origin: image.map_or([0; 2], |i| i.origin) }
    }

    /// Applies the settings to `buf`, any part of the image.
    pub fn apply(&self, buf: &mut Buffer) {
        let origin = [buf.rect.x0.saturating_sub(self.origin[0]), buf.rect.y0.saturating_sub(self.origin[1])];
        let width = (buf.rect.width() as usize).max(1);
        self.tone.apply(&mut buf.px, width, origin);
    }
}
