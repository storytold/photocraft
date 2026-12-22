//! The LUT library as an explicit expansion of Color Lookup: closed by default, so the compact
//! 3D LUT File picker stays the everyday control. "Browse LUT Library" opens the list below it;
//! closing it ends any preview the list started, so the canvas shows the committed LUT again.

use craft::ui::buttons::ToggleButton;
use craft::ui::contract::{Bind, Props as _, Show as _, Sizing};
use egui::{Id, Ui};
use photocraft_doc::{Adjustment, LayerId};
use photocraft_engine::lut_library::LutLibraryExt;
use serde_json::json;

use super::{Current, Pick, browser, id_of, loaded_id};
use crate::PhotocraftApp;

/// Whether the library list is open, kept in egui memory for the whole app (not per layer), so it
/// stays open while the user moves between Color Lookup layers.
const OPEN: &str = "lutlib-expanded";

/// Whether the library list is open.
pub(super) fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(Id::unique(OPEN))).unwrap_or(false)
}

/// The layer's LUT as the list reads it: `none`, a built-in look id, or `custom` (a loaded file).
fn look_of(adj: &Adjustment) -> (String, String) {
    let Adjustment::ColorLookup { name, lut, .. } = adj else { return ("none".into(), String::new()) };
    if lut.is_none() {
        return ("none".into(), name.clone());
    }
    let look = photocraft_engine::adjust_cmds::LOOKS.iter().find(|(_, title)| title == name).map_or("custom", |(id, _)| id);
    (look.to_string(), name.clone())
}

/// The toggle and, while it is on, the list. Returns the LUT the user picked (a click or Enter) for
/// the caller to apply; previews never reach here. Without `enabled` (a document whose pixels a LUT
/// does not change) the toggle is greyed and the list stays away.
pub fn section(app: &mut PhotocraftApp, ui: &mut Ui, layer: LayerId, adj: &Adjustment, enabled: bool) -> Option<Pick> {
    let ctx = ui.ctx().clone();
    let open = is_open(&ctx);
    let toggle = ui.add_enabled_ui(enabled, |ui| ToggleButton::new(tl!("Browse LUT Library"), Bind::given(open)).sizing(Sizing::FillWidth).show(ui)).inner;
    if let Some(&now) = toggle.events.committed() {
        ctx.data_mut(|d| d.insert_temp(Id::unique(OPEN), now));
        if !now {
            end_preview(app, &ctx, layer);
        }
        return None;
    }
    if !open || !enabled {
        return None;
    }
    let (look, name) = look_of(adj);
    let builtins = photocraft_engine::adjust_cmds::LOOKS;
    browser(app, ui, layer, &Current { look: &look, name: &name }, &builtins)
}

/// Record that `pick` is now `layer`'s LUT, so the list marks its row and Recent holds it. Call it only
/// after the adjustment command took it: Color Lookup refuses some files a pack can hold (an input
/// range other than 0 to 1), and those must not look applied.
pub fn applied(app: &mut PhotocraftApp, ctx: &egui::Context, layer: LayerId, pick: &Pick) {
    let Pick::File(path) = pick else { return };
    // The list fills in the name the layer gives the table when it is next drawn.
    ctx.data_mut(|d| d.insert_temp(loaded_id(layer), (path.clone(), String::new())));
    if let Some(id) = app.session.lut_library().and_then(|lib| id_of(lib, path)) {
        let _ = app.run("lut.used", json!({"id": id}));
    }
}

/// Drop the list's preview of `layer` now, without waiting for the next frame.
fn end_preview(app: &mut PhotocraftApp, ctx: &egui::Context, layer: LayerId) {
    let (flag, _): (u64, u64) = ctx.data(|d| d.get_temp(Id::unique("lutlib-previewing"))).unwrap_or_default();
    if flag == layer.0 {
        if app.live_adjust.as_ref().is_some_and(|(l, _)| *l == layer) {
            app.live_adjust = None;
        }
        ctx.data_mut(|d| d.insert_temp(Id::unique("lutlib-previewing"), (0u64, 0u64)));
    }
}
