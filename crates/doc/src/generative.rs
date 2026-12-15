//! A generative layer (Edit › Generative Fill): a layer that keeps every variation the model
//! returned and shows one of them. Like a smart object, it is its own kind of layer: a transform
//! moves every variation with it, and it is rasterized before it can be painted on.

use photocraft_raster::Surface;

/// What a generative layer keeps besides the pixels it shows: the prompt it was made with and
/// every variation, each in the layer's mode and depth, in document coordinates. The layer's own
/// pixels are a copy of `variations[selected]` (copy-on-write, so the copy costs nothing).
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct Generative {
    /// The prompt as typed; empty when the fill continued the picture through the selection.
    pub prompt: String,
    /// The variations in the order they arrived.
    pub variations: Vec<Surface>,
    /// The variation the layer shows.
    pub selected: usize,
}

impl Generative {
    /// A generative layer's data showing its first variation.
    pub fn new(prompt: impl Into<String>, variations: Vec<Surface>) -> Self {
        Generative { prompt: prompt.into(), variations, selected: 0 }
    }

    /// The variation the layer shows, when there is one.
    pub fn shown(&self) -> Option<&Surface> {
        self.variations.get(self.selected)
    }
}
