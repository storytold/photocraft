//! #30291: a font chosen in the Glyphs panel changes the selected type layer, or the Type tool without one.

use super::*;
use crate::app::framework::BuildApp;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type PanelHarness = Harness<'static, Box<PhotocraftApp>>;

fn pick_style(h: &mut PanelHarness, style: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Style").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, style).click();
    h.run_steps(4);
}

fn shown_style(h: &PanelHarness) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, "Style").accesskit_node().value()
}

fn layer_style(h: &PanelHarness) -> String {
    let style = type_tool::target_text(h.state()).expect("a type layer is active").char_runs().remove(0).style;
    type_tool::selected_style(&style)
}

fn entries(h: &PanelHarness) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

#[test]
fn a_chosen_style_changes_the_type_tool_or_the_selected_type_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.sync_views();
    let mut h: PanelHarness =
        Harness::builder().with_size(egui::vec2(400.0, 500.0)).with_max_steps(64).build_app(|ui, app: &mut PhotocraftApp| body(app, ui), app);
    h.run_steps(4);

    // A pixel layer is active: the Type tool takes the font, the document nothing.
    let before = entries(&h);
    pick_style(&mut h, "Bold");
    assert_eq!((h.state().ui.tool_options.type_font.as_str(), h.state().ui.tool_options.type_style.as_str()), ("Inter", "Bold"));
    assert_eq!(entries(&h), before);
    assert_eq!(shown_style(&h).as_deref(), Some("Bold"));

    // A type layer goes before the earlier choice, and the next choice is one state on it.
    h.state_mut().run("type.create", json!({"x": 10, "y": 60, "text": "ab", "font": "Inter", "fontStyle": "Regular"})).unwrap();
    h.run_steps(4);
    assert_eq!(shown_style(&h).as_deref(), Some("Regular"));
    let before = entries(&h);
    pick_style(&mut h, "Bold");
    assert_eq!(layer_style(&h), "Bold");
    assert_eq!(entries(&h)[before.len()..], ["Set Character Style"]);
    assert_eq!(shown_style(&h).as_deref(), Some("Bold"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(layer_style(&h), "Regular");
}
