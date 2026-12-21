//! Domain adapters for the shared asset browser.

pub(crate) mod brush_engine_adapter;
pub(crate) mod brush_picker;
pub(crate) mod brushes;
pub(crate) mod generic_browser;
pub(crate) mod gradients;

pub(crate) use generic_browser::{GenericBrowserAdapter, GenericGroupAction};
pub(crate) mod flat_presets;
pub(crate) mod patterns;
pub(crate) mod shapes;
pub(crate) mod styles;
pub(crate) mod swatches;
