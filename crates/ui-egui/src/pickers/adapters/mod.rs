//! Domain adapters for the shared asset browser.

pub(crate) mod brush_engine_adapter;
pub(crate) mod brush_picker;
pub(crate) mod brushes;
pub(crate) mod generic_browser;
pub(crate) mod gradients;
pub(crate) mod patterns;
pub mod swatches;

pub(crate) use generic_browser::{GenericBrowserAdapter, GenericGroupAction};
