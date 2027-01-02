//! #31507: a section of a type layer's Properties page that is closed on one layer is closed on every other type layer,
//! in another document too.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const SECTIONS: [&str; 5] = ["Character", "Paragraph", "Dynamic Text", "Type Options", "Quick Actions"];

/// A document with a pixel layer and two type layers: the three layers, the second type layer active.
fn document(app: &mut PhotocraftApp) -> [u64; 3] {
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    let pixel = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let [a, b] =
        ["First", "Second"].map(|text| app.run("type.create", json!({"x": 40, "y": 100, "text": text, "size": 24})).unwrap()["layer"].as_u64().unwrap());
    [pixel, a, b]
}

fn harness() -> (H, [u64; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let layers = document(&mut app);
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(600.0, 2400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(6);
    (h, layers)
}

fn select(h: &mut H, layer: u64) {
    h.state_mut().run("layer.select", json!({"layer": layer})).unwrap();
    h.run_steps(6);
}

/// Whether the section `name` is open.
fn open(h: &H, name: &str) -> bool {
    let header = h.query_all_by_role_and_label(Role::Button, name).find_map(|n| n.accesskit_node().data().is_expanded());
    header.unwrap_or_else(|| panic!("no section {name}"))
}

fn toggle(h: &mut H, name: &str) {
    let header = h.query_all_by_role_and_label(Role::Button, name).find(|n| n.accesskit_node().data().is_expanded().is_some());
    header.unwrap_or_else(|| panic!("no section {name}")).click_accesskit();
    h.run_steps(3);
}

#[test]
fn a_section_closed_on_one_type_layer_is_closed_on_the_others() {
    let (mut h, [_, a, b]) = harness();
    let states = |h: &H| SECTIONS.map(|name| open(h, name));
    assert_eq!(states(&h), [true; 5], "all start open");
    // Each closes on the layer shown, and the other layer shows it closed, alone with those before it.
    for (at, (name, other)) in SECTIONS.into_iter().zip([a, b, a, b, a]).enumerate() {
        let expected = std::array::from_fn(|i| i > at);
        toggle(&mut h, name);
        assert_eq!(states(&h), expected, "{name} closes alone");
        select(&mut h, other);
        assert_eq!(states(&h), expected, "{name} on the other layer");
    }
    for name in SECTIONS {
        toggle(&mut h, name);
    }
    select(&mut h, b);
    assert_eq!(states(&h), [true; 5], "opened there, open here");
}

/// Another document's type layers share the state; another layer kind keeps its own Quick Actions (not measured, so as
/// before).
#[test]
fn a_second_document_shares_the_state_and_a_pixel_layer_does_not() {
    let (mut h, [pixel, ..]) = harness();
    toggle(&mut h, "Paragraph");
    toggle(&mut h, "Quick Actions");
    select(&mut h, pixel);
    assert!(open(&h, "Quick Actions"), "a pixel layer");
    document(h.state_mut());
    h.state_mut().sync_views();
    h.run_steps(6);
    assert_eq!(SECTIONS.map(|name| open(&h, name)), [true, false, true, true, false]);
}

fn size_field(h: &H) -> egui_kittest::Node<'_> {
    let node = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Font size")));
    node.expect("the size field")
}

#[test]
fn a_value_being_typed_stays_with_its_layer() {
    let (mut h, [_, a, b]) = harness();
    let size = |h: &H, layer: u64| match &h.state().session.active().unwrap().doc.layer(photocraft_doc::LayerId(layer)).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.size_pt,
        _ => panic!("a type layer"),
    };
    let before = size(&h, a);
    let shown = |h: &H| size_field(h).accesskit_node().value().unwrap_or_default();
    let untouched = shown(&h);
    size_field(&h).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("77".into()));
    h.run_steps(2);
    assert!(shown(&h).contains("77"), "the typing reached the field: {}", shown(&h));
    select(&mut h, a);
    assert_eq!(shown(&h), untouched, "the field shows {a}'s own size");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(size(&h, a), before, "what was typed on {b} does not reach {a}");
}
