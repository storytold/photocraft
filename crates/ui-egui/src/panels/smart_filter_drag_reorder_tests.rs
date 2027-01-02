//! #35031: Smart Filter sub-rows reorder when dragged within their layer in the Layers panel,
//! while layer Effects sub-rows stay non-reorderable.

use egui::{Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{drag, row};

fn harness() -> (Harness<'static, Box<PhotocraftApp>>, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Smart"})).unwrap();
    s.execute("edit.fill", json!({"color": "#806040"})).unwrap();
    let layer = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    s.execute("filter.other.offset", json!({"horizontal": 4, "vertical": 0})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    s.execute("layer.layerStyle.colorOverlay", json!({"color": "#ff8000"})).unwrap();
    let mut h = Harness::builder().with_size(vec2(1440.0, 1200.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(8);
    (h, LayerId(layer))
}

fn filter_commands(h: &Harness<'_, Box<PhotocraftApp>>, id: LayerId) -> Vec<String> {
    let doc = &h.state().session.active().unwrap().doc;
    let LayerContent::Smart(sm) = &doc.layer(id).unwrap().content else { return Vec::new() };
    sm.smart_filters.iter().map(|f| f.command.clone()).collect()
}

fn effects(h: &Harness<'_, Box<PhotocraftApp>>, id: LayerId) -> Vec<&'static str> {
    h.state().session.active().unwrap().doc.layer(id).unwrap().effects.items.iter().map(photocraft_doc::Effect::label).collect()
}

#[test]
fn dragging_smart_filter_sub_row_reorders_within_layer_while_effects_stay_fixed() {
    let (mut h, id) = harness();
    assert_eq!(filter_commands(&h, id), ["filter.blur.gaussianBlur", "filter.other.offset"]);
    assert_eq!(effects(&h, id), ["Color Overlay", "Drop Shadow"]);
    let steps = h.state().session.active().unwrap().history.past_len();

    // Displayed top-to-bottom in reverse execution order: Offset is above Gaussian Blur.
    // Dragging Gaussian Blur above Offset reorders the filter stack to [Offset, Gaussian Blur].
    let from = row(&h, "Gaussian Blur").center();
    let offset_rect = row(&h, "Offset");
    let above_offset = Pos2::new(offset_rect.center().x, offset_rect.top() + 2.0);
    drag(&mut h, from, above_offset, Modifiers::NONE);
    assert_eq!(filter_commands(&h, id), ["filter.other.offset", "filter.blur.gaussianBlur"]);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1, "one history step");

    // Dragging an effect row over a sibling effect row still does not reorder Effects.
    let from_fx = row(&h, "Drop Shadow").center();
    let overlay_rect = row(&h, "Color Overlay");
    let above_overlay = Pos2::new(overlay_rect.center().x, overlay_rect.top() + 2.0);
    drag(&mut h, from_fx, above_overlay, Modifiers::NONE);
    assert_eq!(effects(&h, id), ["Color Overlay", "Drop Shadow"]);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1);
}
