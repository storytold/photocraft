//! #31444: the Layers panel's blend list greys the modes the document's colour mode and depth can't use, as in the
//! reference application, and neither the pointer, the arrow keys nor the blend mode keys pick one.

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
use crate::PhotocraftApp;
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

/// A document of `mode` and `depth` with one layer above the Background.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// The real window on [`session`]'s document, the Move tool active.
fn window(mode: &str, depth: u32) -> H {
    let mut h = harness(session(mode, depth));
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);
    h
}

/// The active layer's mode and the History's length.
fn blend_and_history(app: &PhotocraftApp) -> (BlendMode, usize) {
    let st = app.session.active().unwrap();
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

fn blend_key(app: &mut PhotocraftApp, command: impl Into<CommandRef>) {
    assert!(crate::blend_keys::fired(app, &crate::blend_keys::test_fired(command.into())), "the key is taken");
}

/// The labels of the entries `modes` greys.
fn greyed(modes: &[craft::ui::contract::Entry<String>]) -> Vec<&'static str> {
    modes.iter().filter(|e| !e.is_separator() && !e.is_enabled()).filter_map(|e| BlendMode::from_key(e.value()?)).map(BlendMode::label).collect()
}

#[test]
fn the_list_greys_what_the_colour_mode_and_depth_cannot_use() {
    for (mode, depth, want) in [("grayscale", 8, GRAY), ("lab", 8, LAB), ("rgb", 32, RGB_32), ("cmyk", 8, &[]), ("rgb", 8, &[]), ("rgb", 16, &[])] {
        let app = PhotocraftApp::new(session(mode, depth), Default::default());
        let tree = PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
        for group in [false, true] {
            let listed = tree.blend_modes(group, "normal");
            assert_eq!(greyed(&listed), want, "{mode} {depth}, group {group}");
            let entries = listed.iter().filter(|e| !e.is_separator()).count();
            assert_eq!(entries, BlendMode::LAYER_MODES.len() + usize::from(group), "{mode} {depth}: every mode stays listed");
        }
    }
}

/// The greyed run Darker Color, separator is passed over from Linear Burn to Lighten. A layer may also hold a mode its
/// document greys (a changed colour mode, an opened file): the field shows it, and the Mode filter still finds it.
#[test]
fn the_pointer_and_the_arrow_keys_cannot_pick_a_greyed_mode_but_a_layer_may_hold_one() {
    let mut h = window("grayscale", 8);
    let start = blend_and_history(h.state());
    open_list(&mut h);
    let (at, disabled) = option(&h, "Darker Color");
    assert!(disabled, "Darker Color is greyed");
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(blend_and_history(h.state()), start, "a click on a greyed mode changes nothing");
    h.key_press(Key::Escape);
    h.run_steps(4);

    h.state_mut().run("layer.setProps", json!({"blend": "Linear Burn"})).unwrap();
    h.run_steps(4);
    open_list(&mut h);
    assert!(!option(&h, "Linear Burn").1, "Linear Burn is live");
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(blend_and_history(h.state()).0, BlendMode::Lighten, "Down from Linear Burn passes over Darker Color");

    h.state_mut().run("layer.setProps", json!({"blend": "Luminosity"})).unwrap();
    h.state_mut().ui.layer_filter.by = FilterBy::Mode;
    h.run_steps(4);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Blend Mode").accesskit_node().value().as_deref(), Some("Luminosity"));
    let app = h.state();
    let tree = PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
    assert!(greyed(&tree.filter_blend_modes("normal")).is_empty(), "the filter's list offers every mode");
}

#[test]
fn the_blend_mode_keys_pass_over_greyed_modes() {
    let mut app = PhotocraftApp::new(session("grayscale", 8), Default::default());
    app.ui.tool = Tool::Move;
    let start = blend_and_history(&app);
    blend_key(&mut app, BlendShortcut::Luminosity);
    assert_eq!(blend_and_history(&app), start, "the letter of a greyed mode picks nothing");
    blend_key(&mut app, BlendStep::Previous);
    assert_eq!(blend_and_history(&app).0, BlendMode::Divide, "a step back from Normal wraps past the greyed colour modes");
    // The Color Replacement tool's letters set the layer's mode too.
    app.ui.tool = Tool::ColorReplacement;
    let before = blend_and_history(&app);
    blend_key(&mut app, BlendShortcut::Hue);
    assert_eq!(blend_and_history(&app), before, "nor with the Color Replacement tool");
    blend_key(&mut app, BlendShortcut::Multiply);
    assert_eq!(blend_and_history(&app).0, BlendMode::Multiply, "a live mode's letter still does");
}
