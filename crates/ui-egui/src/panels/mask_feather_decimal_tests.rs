//! #31689: the layer mask's Feather keeps one typed decimal and always shows one, in the decimal sign of the user's
//! region. Density, a vector mask's Feather, the keys and the slider work as before.
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::Layer;
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn frames(h: &mut H, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        h.state_mut().framework_before_input(&ctx);
        h.step();
        h.state_mut().framework_before_input(&ctx);
        crate::shortcuts::handle(h.state_mut(), &ctx);
    }
}

/// The mask page of Properties at Density 50 % and Feather 20 px in the number region `region`: a layer mask's, or
/// with `vector` a vector mask's.
fn panel(region: Option<&str>, vector: bool) -> H {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    let kind = if vector { "vectorMask" } else { "layerMask" };
    session.execute(&format!("layer.{kind}.revealAll"), json!({})).unwrap();
    session.execute(&format!("layer.{kind}.edit"), json!({"density": 50.0, "feather": 20.0})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.ui.mask_target = !vector;
    app.ui.vector_mask_target = vector;
    if let Some(region) = region {
        app.framework.use_number_region(region);
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    frames(&mut h, 4);
    h
}

fn layer(h: &H) -> Layer {
    let s = h.state().session.active().unwrap();
    s.doc.layer(s.active_layer.unwrap()).unwrap().clone()
}

/// The layer mask's Density and Feather.
fn mask(h: &H) -> (f32, f32) {
    let mask = layer(h).mask.unwrap();
    (mask.density, mask.feather)
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn field<'h>(h: &'h H, label: &str) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

fn shown(h: &H, label: &str) -> String {
    field(h, label).accesskit_node().value().unwrap_or_default()
}

fn write(h: &mut H, label: &str, text: &str) {
    field(h, label).click();
    frames(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    frames(h, 1);
    for c in text.chars() {
        h.event(Event::Text(c.into()));
        frames(h, 1);
    }
}

fn enter(h: &mut H, label: &str, text: &str, commit: Key) {
    write(h, label, text);
    h.key_press(commit);
    frames(h, 4);
}

#[test]
fn a_typed_tenth_stays_in_the_field_and_the_document() {
    for (region, text, value, reads) in [
        (None, "12.5", 12.5, "12.5"),
        (None, "0.3", 0.3, "0.3"),
        (None, "999.9", 999.9, "999.9"),
        (None, "7", 7.0, "7.0"),
        (None, "0", 0.0, "0.0"),
        (Some("de-DE"), "12,5", 12.5, "12,5"),
        (Some("de-DE"), "0", 0.0, "0,0"),
    ] {
        for commit in [Key::Enter, Key::Tab] {
            let what = format!("{text} in {region:?} {commit:?}");
            let mut h = panel(region, false);
            let before = steps(&h);
            enter(&mut h, "Feather", text, commit);
            assert_eq!(mask(&h), (0.5, value), "{what}");
            assert_eq!(shown(&h, "Feather"), format!("{reads} px"), "{what}");
            assert_eq!(steps(&h), before + 1, "{what}: one history step");
            let session = &h.state().session;
            assert_eq!(session.active().unwrap().history.entries().last().map(String::as_str), Some("Layer Mask Feather Change"), "{what}");
        }
    }
}

#[test]
fn an_untouched_field_shows_one_decimal() {
    for (feather, reads) in [(0.0, "0.0 px"), (20.0, "20.0 px"), (12.34, "12.3 px"), (1000.0, "1000.0 px")] {
        let mut h = panel(None, false);
        h.state_mut().run("layer.layerMask.edit", json!({"feather": feather})).unwrap();
        frames(&mut h, 3);
        assert_eq!(shown(&h, "Feather"), reads);
        assert!((mask(&h).1 - feather as f32).abs() < 1e-4, "showing {reads} leaves the document's value");
    }
}

#[test]
fn density_still_takes_whole_percentages() {
    let mut h = panel(None, false);
    enter(&mut h, "Density", "62.4", Key::Enter);
    assert!((mask(&h).0 - 0.62).abs() < 1e-5, "{:?}", mask(&h));
    assert_eq!(shown(&h, "Density"), "62 %");
}

#[test]
fn a_vector_masks_feather_stays_whole() {
    let mut h = panel(None, true);
    assert_eq!(shown(&h, "Feather"), "20 px");
    enter(&mut h, "Feather", "12.5", Key::Enter);
    assert_eq!(layer(&h).vector_mask.unwrap().feather, 13.0);
}

#[test]
fn the_keys_still_move_by_whole_pixels() {
    for (modifiers, key, after) in [
        (Modifiers::NONE, Key::ArrowUp, 21.0),
        (Modifiers::NONE, Key::ArrowDown, 19.0),
        (Modifiers::SHIFT, Key::ArrowUp, 30.0),
        (Modifiers::ALT, Key::ArrowUp, 21.0),
    ] {
        let mut h = panel(None, false);
        field(&h, "Feather").click();
        frames(&mut h, 2);
        h.key_press_modifiers(modifiers, key);
        frames(&mut h, 3);
        assert_eq!(mask(&h).1, after, "{modifiers:?} {key:?}");
    }
}

#[test]
fn the_slider_still_sets_the_value_under_the_pointer() {
    let mut h = panel(None, false);
    let r = h.query_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().as_deref() == Some("Feather")).expect("the slider").rect();
    let at = |t: f32| pos2(r.left() + 7.0 + (r.width() - 14.0) * t, r.center().y);
    h.hover_at(at(0.2));
    frames(&mut h, 1);
    h.event(Event::PointerButton { pos: at(0.2), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    frames(&mut h, 1);
    h.hover_at(at(0.5));
    frames(&mut h, 2);
    h.event(Event::PointerButton { pos: at(0.5), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    frames(&mut h, 3);
    // The cubic curve: halfway is 125 px.
    assert!((mask(&h).1 - 125.0).abs() < 5.0, "{:?}", mask(&h));
}

#[test]
fn the_range_alert_words_the_range_with_the_decimal() {
    let mut h = panel(None, false);
    enter(&mut h, "Feather", "2000", Key::Enter);
    assert_eq!(mask(&h).1, 1000.0);
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let message = dialogs.iter().find_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).expect("an alert");
    assert!(message.contains("0.0 px") && message.contains("1000.0 px"), "{message}");
}
