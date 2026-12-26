//! #30291: a font chosen in the Glyphs panel changes the selected type layer, or the Type tool without one.

use super::*;
use crate::app::framework::BuildApp;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type PanelHarness = Harness<'static, Box<PhotocraftApp>>;

fn pick(h: &mut PanelHarness, list: &str, name: &str) {
    h.get_by_role_and_label(Role::ComboBox, list).click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, name).click();
    h.run_steps(4);
}

/// The family and style the panel shows.
fn shown(h: &PanelHarness) -> [String; 2] {
    ["Font", "Style"].map(|list| h.get_by_role_and_label(Role::ComboBox, list).accesskit_node().value().unwrap_or_default())
}

fn tool(h: &PanelHarness) -> [String; 2] {
    let o = &h.state().ui.tool_options;
    [o.type_font.clone(), o.type_style.clone()]
}

fn layer(h: &PanelHarness) -> [String; 2] {
    let style = type_tool::target_text(h.state()).expect("a type layer is active").char_runs().remove(0).style;
    [style.font_family.clone(), type_tool::selected_style(&style)]
}

fn entries(h: &PanelHarness) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

#[test]
fn a_chosen_font_changes_the_type_tool_or_the_selected_type_layer() {
    let families = type_tool::families();
    let other = families.iter().find(|f| *f != "Inter").expect("a second bundled family").as_str();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.sync_views();
    let mut h: PanelHarness =
        Harness::builder().with_size(egui::vec2(400.0, 500.0)).with_max_steps(64).build_app(|ui, app: &mut PhotocraftApp| body(app, ui), app);
    h.run_steps(4);

    // A pixel layer is active: the Type tool takes the font, the document nothing.
    let before = entries(&h);
    pick(&mut h, "Style", "Bold");
    assert_eq!(tool(&h), ["Inter", "Bold"]);
    pick(&mut h, "Font", other);
    assert_eq!(tool(&h)[0], other);
    assert_eq!(shown(&h)[0], other);
    assert_eq!(entries(&h), before);

    // A type layer's own font goes before the tool's, and each choice is one state on the layer.
    h.state_mut().run("type.create", json!({"x": 10, "y": 60, "text": "ab", "font": "Inter", "fontStyle": "Regular"})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h), ["Inter", "Regular"]);
    let before = entries(&h);
    pick(&mut h, "Style", "Bold");
    assert_eq!(layer(&h), ["Inter", "Bold"]);
    assert_eq!(shown(&h), ["Inter", "Bold"]);
    pick(&mut h, "Font", other);
    assert_eq!(layer(&h)[0], other);
    assert_eq!(shown(&h)[0], other);
    assert_eq!(entries(&h)[before.len()..], ["Set Character Style", "Set Character Style"]);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(layer(&h), ["Inter", "Bold"]);
}
