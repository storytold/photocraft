//! Remove's waiting strokes dim the real Layers paint and both answers restore it (#16983).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness};
use crate::state::Tool;

/// Read the painted label color, including egui's text opacity.
fn label_color(h: &H) -> egui::Color32 {
    fn find(shape: &egui::Shape) -> Option<egui::Color32> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == "Paint test layer" => {
                let color = text.galley.job.sections.first().map_or(text.fallback_color, |s| s.format.color);
                let color = if color == egui::Color32::PLACEHOLDER { text.fallback_color } else { color };
                Some(text.override_text_color.unwrap_or(color).gamma_multiply(text.opacity_factor))
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(find),
            egui::Shape::PaintChunk(shapes) => shapes.iter().find_map(|clipped| find(&clipped.shape)),
            _ => None,
        }
    }
    h.output().shapes.iter().find_map(|clipped| find(&clipped.shape)).expect("the layer label is painted")
}

#[test]
fn waiting_remove_dims_layer_paint_until_apply_or_reset() {
    let mut session = Session::new();
    session.edit_prefs(|p| p.general.auto_show_home_screen = false);
    session.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Paint test layer"})).unwrap();
    session.execute("edit.fill", json!({"contents": "color", "color": "#4477aa"})).unwrap();
    let mut h = harness(session);
    h.state_mut().ui.tool = Tool::Remove;
    h.state_mut().ui.tool_options.remove_after_each_stroke = false;
    h.run_steps(6);
    let free = label_color(&h);
    let history = h.state().session.active().unwrap().history.past_len();
    for apply in [false, true] {
        crate::retouch_ui::remove_pending_add(h.state_mut(), &[[30.0, 30.0, 1.0], [60.0, 60.0, 1.0]]);
        h.run_steps(6);
        assert!(!h.state().remove_pending.is_empty());
        let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
        assert!(panel.get_by_role_and_label(Role::TreeItem, "Paint test layer").accesskit_node().is_disabled());
        let dim = label_color(&h);
        assert!(
            dim.r() <= free.r()
                && dim.g() <= free.g()
                && dim.b() <= free.b()
                && dim.a() <= free.a()
                && (dim.r() < free.r() || dim.g() < free.g() || dim.b() < free.b() || dim.a() < free.a()),
            "waiting paint {dim:?} is dimmer than {free:?}"
        );
        assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
        let answered = if apply { crate::retouch_ui::remove_pending_commit(h.state_mut()) } else { crate::retouch_ui::remove_pending_cancel(h.state_mut()) };
        assert!(answered);
        assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
        h.run_steps(6);
        assert!(h.state().remove_pending.is_empty());
        assert_eq!(label_color(&h), free, "the label returns to its normal paint");
        let panel = h.get_by_role_and_label(Role::TabPanel, "Layers");
        assert!(!panel.get_by_role_and_label(Role::TreeItem, "Paint test layer").accesskit_node().is_disabled());
    }
}
