//! #31444: the Layers panel's blend list greys the modes the document's colour mode and depth can't use, as in the
//! reference application, and neither the pointer, the arrow keys nor the blend mode keys pick one. The real window.

use craft::layers::ui::filter::FilterBy;
use craft::layers::ui::tree::LayerTree;
use craft::ui::patterns::blend_keys::{BlendShortcut, BlendStep};
use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::BlendMode;
use photocraft_engine::Session;
use serde_json::json;

use super::PhotoLayers;
use crate::layers_panel_nodes::{H, click, harness};
use crate::state::Tool;

const GRAY: &[&str] = &["Darker Color", "Lighter Color", "Hue", "Saturation", "Color", "Luminosity"];
const LAB: &[&str] = &["Darken", "Color Burn", "Lighten", "Color Dodge", "Difference", "Exclusion", "Subtract", "Divide"];
const RGB_32: &[&str] = &[
    "Color Burn",
    "Linear Burn",
    "Screen",
    "Color Dodge",
    "Overlay",
    "Soft Light",
    "Hard Light",
    "Vivid Light",
    "Linear Light",
    "Pin Light",
    "Hard Mix",
    "Exclusion",
];

/// The real window on a document of `mode` and `depth` with one layer above the Background, the Move tool active.
fn window(mode: &str, depth: u32) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let mut h = harness(s);
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);
    h
}

/// The active layer's mode and the History's length.
fn blend_and_history(h: &H) -> (BlendMode, usize) {
    let st = h.state().session.active().unwrap();
    (st.doc.layer(st.active_layer.unwrap()).unwrap().blend, st.history.past_len())
}

fn open_list(h: &mut H) {
    let at = h.get_by_role_and_label(Role::ComboBox, "Blend Mode").rect().center();
    click(h, at, Modifiers::NONE);
}

/// The open list's row named `label`: its centre and whether it is greyed.
fn option(h: &H, label: &str) -> (Pos2, bool) {
    let row = h.get_by_role_and_label(Role::ListBoxOption, label);
    (row.rect().center(), row.accesskit_node().is_disabled())
}

fn blend_key(h: &mut H, command: impl Into<CommandRef>) {
    assert!(crate::blend_keys::fired(h.state_mut(), &crate::blend_keys::test_fired(command.into())), "the key is taken");
    h.run_steps(3);
}

/// The labels of the entries `modes` greys.
fn greyed(modes: &[craft::ui::contract::Entry<String>]) -> Vec<&'static str> {
    modes.iter().filter(|e| !e.is_separator() && !e.is_enabled()).filter_map(|e| BlendMode::from_key(e.value()?)).map(BlendMode::label).collect()
}

#[test]
fn the_list_greys_what_the_colour_mode_and_depth_cannot_use() {
    for (mode, depth, want) in [("grayscale", 8, GRAY), ("lab", 8, LAB), ("rgb", 32, RGB_32), ("cmyk", 8, &[]), ("rgb", 8, &[]), ("rgb", 16, &[])] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let app = crate::PhotocraftApp::new(s, Default::default());
        let tree = PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
        for group in [false, true] {
            let listed = tree.blend_modes(group, "normal");
            assert_eq!(greyed(&listed), want, "{mode} {depth}, group {group}");
            let entries = listed.iter().filter(|e| !e.is_separator()).count();
            assert_eq!(entries, BlendMode::LAYER_MODES.len() + usize::from(group), "{mode} {depth}: every mode stays listed");
        }
    }
}

#[test]
fn the_pointer_and_the_arrow_keys_cannot_pick_a_greyed_mode() {
    // The greyed mode, and the live ones around the greyed run it is in.
    for (mode, depth, refused, before, after) in [
        ("grayscale", 8, "Darker Color", "Linear Burn", "Lighten"),
        ("lab", 8, "Darken", "Dissolve", "Multiply"),
        ("rgb", 32, "Screen", "Lighten", "Linear Dodge (Add)"),
    ] {
        let mut h = window(mode, depth);
        let start = blend_and_history(&h);
        open_list(&mut h);
        let (at, disabled) = option(&h, refused);
        assert!(disabled, "{mode} {depth}: {refused} is greyed");
        click(&mut h, at, Modifiers::NONE);
        assert_eq!(blend_and_history(&h), start, "{mode} {depth}: a click on {refused} changes nothing");
        h.key_press(Key::Escape);
        h.run_steps(4);

        open_list(&mut h);
        let (at, disabled) = option(&h, before);
        assert!(!disabled, "{mode} {depth}: {before} is live");
        click(&mut h, at, Modifiers::NONE);
        assert_eq!(blend_and_history(&h).0.label(), before);
        open_list(&mut h);
        h.key_press(Key::ArrowDown);
        h.run_steps(3);
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!(blend_and_history(&h).0.label(), after, "{mode} {depth}: Down from {before} passes over {refused}");
    }
}

#[test]
fn the_blend_mode_keys_pass_over_greyed_modes() {
    let mut h = window("grayscale", 8);
    let start = blend_and_history(&h);
    blend_key(&mut h, BlendShortcut::Luminosity);
    assert_eq!(blend_and_history(&h), start, "the letter of a greyed mode picks nothing");
    blend_key(&mut h, BlendStep::Previous);
    assert_eq!(blend_and_history(&h).0, BlendMode::Divide, "a step back from Normal wraps past the greyed colour modes");
    // The Color Replacement tool's letters set the layer's mode too.
    h.state_mut().ui.tool = Tool::ColorReplacement;
    let before = blend_and_history(&h);
    blend_key(&mut h, BlendShortcut::Hue);
    assert_eq!(blend_and_history(&h), before, "nor with the Color Replacement tool");
    blend_key(&mut h, BlendShortcut::Multiply);
    assert_eq!(blend_and_history(&h).0, BlendMode::Multiply, "a live mode's letter still does");
}

/// A layer may hold a mode its document greys (a changed colour mode, an opened file): the field shows it, and the Mode
/// filter still finds it.
#[test]
fn a_layer_that_holds_a_greyed_mode_keeps_it_and_the_filter_finds_it() {
    let mut h = window("grayscale", 8);
    h.state_mut().run("layer.setProps", json!({"blend": "Luminosity"})).unwrap();
    h.state_mut().ui.layer_filter.by = FilterBy::Mode;
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Blend Mode").accesskit_node().value().as_deref(), Some("Luminosity"));
    let app = h.state();
    let tree = PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
    assert!(greyed(&tree.filter_blend_modes("normal")).is_empty(), "the filter's list offers every mode");
}
