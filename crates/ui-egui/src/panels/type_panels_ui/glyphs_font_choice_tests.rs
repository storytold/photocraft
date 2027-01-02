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

fn panel() -> PanelHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app.sync_views();
    let mut h: PanelHarness =
        Harness::builder().with_size(egui::vec2(400.0, 500.0)).with_max_steps(64).build_app(|ui, app: &mut PhotocraftApp| body(app, ui), app);
    h.run_steps(4);
    h
}

/// A family other than Inter.
fn other_family() -> String {
    type_tool::families().iter().find(|f| *f != "Inter").expect("a second bundled family").to_string()
}

fn create(h: &mut PanelHarness, font: &str) -> u64 {
    create_styled(h, font, "Regular")
}

fn create_styled(h: &mut PanelHarness, font: &str, style: &str) -> u64 {
    let made = h.state_mut().run("type.create", json!({"x": 10, "y": 60, "text": "ab", "font": font, "fontStyle": style})).unwrap();
    h.run_steps(4);
    made["layer"].as_u64().expect("the new layer")
}

#[test]
fn a_chosen_font_changes_the_type_tool_or_the_selected_type_layer() {
    let other = &*other_family();
    let mut h = panel();

    // A pixel layer is active: the Type tool takes the font, the document nothing.
    let before = entries(&h);
    pick(&mut h, "Style", "SemiBold");
    assert_eq!(tool(&h), ["Inter", "SemiBold"]);
    pick(&mut h, "Font", other);
    assert_eq!(tool(&h)[0], other);
    assert_eq!(shown(&h)[0], other);
    assert_eq!(entries(&h), before);

    // A type layer's own font goes before the tool's, and each choice is one state on the layer.
    create(&mut h, "Inter");
    assert_eq!(shown(&h), ["Inter", "Regular"]);
    let before = entries(&h);
    pick(&mut h, "Style", "SemiBold");
    assert_eq!(layer(&h), ["Inter", "SemiBold"]);
    assert_eq!(shown(&h), ["Inter", "SemiBold"]);
    pick(&mut h, "Font", other);
    assert_eq!(layer(&h)[0], other);
    assert_eq!(shown(&h)[0], other);
    assert_eq!(entries(&h)[before.len()..], ["Set Character Style", "Set Character Style"]);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(layer(&h), ["Inter", "SemiBold"]);
}

/// #30292: after a pick the panel still follows the layers, and a style goes to all of them without their family.
#[test]
fn the_panel_follows_the_type_layer_and_a_style_keeps_each_family() {
    let other = &*other_family();
    let mut h = panel();
    let inter = create(&mut h, "Inter");
    pick(&mut h, "Style", "SemiBold");
    let second = create_styled(&mut h, other, "SemiBold");
    assert_eq!(shown(&h)[0], other);
    h.state_mut().run("layer.select", json!({"layer": inter})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h), ["Inter", "SemiBold"]);

    h.state_mut().run("layer.select", json!({"layer": second})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": inter, "mode": "add"})).unwrap();
    h.run_steps(4);
    assert_eq!(shown(&h)[0], "Inter");
    let before = entries(&h);
    pick(&mut h, "Style", "Regular");
    assert_eq!(entries(&h).len(), before.len() + 1);
    assert_eq!(layer(&h), ["Inter", "Regular"]);
    h.state_mut().run("layer.select", json!({"layer": second})).unwrap();
    assert_eq!(layer(&h), [other, "Regular"]);
}

#[test]
fn a_font_chosen_during_a_text_edit_changes_only_the_panel_until_the_edit_ends() {
    let other = &*other_family();
    let mut h = panel();
    let id = create(&mut h, "Inter");
    let (tool_before, before) = (tool(&h), entries(&h));
    h.state_mut().ui.text_edit = Some(crate::state::TextEdit {
        layer: id,
        document: None,
        caret: 2,
        anchor: 2,
        session: "glyph-font".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    });
    h.run_steps(4);
    pick(&mut h, "Font", other);
    assert_eq!(shown(&h)[0], other);
    assert_eq!(layer(&h)[0], "Inter");
    assert_eq!(tool(&h), tool_before);
    assert_eq!(entries(&h), before);
    h.state_mut().ui.text_edit = None;
    h.run_steps(4);
    assert_eq!(shown(&h)[0], "Inter");
}
