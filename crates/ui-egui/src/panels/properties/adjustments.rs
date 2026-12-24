//! The Adjustments panel: a grid of one-click adjustment layers.

use craft::imaging::ui::adjust::{AdjustmentKind, AdjustmentsPanel};
use craft::ui::runtime::env::Label;
use craft::ui::style::GlyphRole;
use serde_json::json;

use crate::PhotocraftApp;

/// The Adjustments panel body: every adjustment kind, in the framework's order. A pick adds that
/// adjustment layer; the command brings Properties forward to edit it. The pick is the pass's own
/// click, so a rerun pass of the frame adds no second layer.
///
/// A kind whose command can't run now is greyed, as in the Layer menu and the Layers panel's new-adjustment
/// menu, and says the command's reason when it gives one (#26481, #27419).
pub(crate) fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let disabled: Vec<(AdjustmentKind, Option<Label>)> = AdjustmentKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let id = command(kind);
            (!crate::menus::is_enabled(app, &id)).then(|| (kind, app.session.disabled_reason(&id).map(|why| tl!(&why).to_string().into())))
        })
        .collect();
    let shown = AdjustmentsPanel::new(tl!("Adjustments")).glyphs(GlyphRole::ToolRail).disabled(&disabled).show(ui);
    let Some(kind) = shown.picked else { return };
    let _ = app.run(&command(kind), json!({}));
}

/// The command that adds an adjustment layer of `kind`.
fn command(kind: AdjustmentKind) -> String {
    format!("layer.newAdjustmentLayer.{}", kind.key())
}
