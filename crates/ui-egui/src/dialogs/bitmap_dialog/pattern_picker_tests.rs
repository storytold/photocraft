//! #29013: Image › Mode › Bitmap's "Custom Pattern:" row picks from the pattern library. It is always in the dialog:
//! live while the method is Custom Pattern, showing the current pattern and opening the picker, and greyed with the
//! other four methods. OK converts with the pattern picked in the dialog, whatever the Patterns panel has selected.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::*;
use crate::warp_text_dialog_tests::harness;

/// A 40×20 grayscale document in eight bands from dark to light, so every pattern dithers it differently.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20, "mode": "grayscale"})).unwrap();
    for band in 0..8 {
        let level = 16 + band * 32;
        app.run("select.rect", json!({"x": band * 5, "y": 0, "width": 5, "height": 20})).unwrap();
        app.run("edit.fill", json!({"color": format!("#{level:02x}{level:02x}{level:02x}")})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app
}

/// The Bitmap dialog over `app`, drawn as the window draws it, with `method` chosen under "Use:".
fn dialog(app: Box<PhotocraftApp>, method: &str) -> (Harness<'static, Box<PhotocraftApp>>, craft::ui::dialog::DialogId) {
    let mut app = app;
    let id = crate::filter_dialog::open(&mut app, COMMAND).expect("the Bitmap dialog opens");
    let mut h = harness(app);
    set(&mut h, id, "method", json!(method));
    (h, id)
}

fn set(h: &mut Harness<'static, Box<PhotocraftApp>>, id: craft::ui::dialog::DialogId, key: &str, value: Value) {
    let ctx = h.state().ctx().clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(3);
}

/// The "Custom Pattern:" swatch: the name it shows, and whether it is greyed. `None` when the row is not drawn.
fn swatch(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<(String, bool)> {
    let node = h.query_all_by_label("Custom Pattern").find(|n| n.accesskit_node().role() == Role::ComboBox)?;
    let node = node.accesskit_node();
    Some((node.value().unwrap_or_default(), node.is_disabled()))
}

/// The pattern the Patterns panel has selected, which the field starts on.
fn current(app: &PhotocraftApp) -> photocraft_doc::Pattern {
    photocraft_engine::pattern_cmds::resolve(&app.session, "").expect("the library has a pattern").clone()
}

/// The library's patterns other than `id`.
fn others(app: &PhotocraftApp, id: &str) -> Vec<photocraft_doc::Pattern> {
    app.session.patterns.items.iter().filter(|p| p.id != id).cloned().collect()
}

/// Which pixels of the active document are white, row by row.
fn pixels(app: &PhotocraftApp) -> Vec<bool> {
    let doc = &app.session.active().expect("a document").doc;
    let surface = doc.layers[0].surface().expect("the background's pixels");
    (0..doc.size.height as i32).flat_map(|y| (0..doc.size.width as i32).map(move |x| (x, y))).map(|(x, y)| surface.pixel(x, y)[0] > 0.5).collect()
}

#[test]
fn custom_pattern_makes_the_swatch_live_on_the_current_pattern() {
    let app = app();
    let name = current(&app).name;
    let (h, _) = dialog(app, "customPattern");
    assert_eq!(swatch(&h), Some((name, false)), "live, showing the Patterns panel's pattern");
}

#[test]
fn the_other_methods_keep_the_row_greyed() {
    for method in ["threshold", "pattern", "diffusion", "halftone"] {
        let (h, _) = dialog(app(), method);
        let (_, greyed) = swatch(&h).unwrap_or_else(|| panic!("{method}: the Custom Pattern row is in the dialog"));
        assert!(greyed, "{method}: the Custom Pattern swatch is greyed");
    }
}

#[test]
fn the_swatch_opens_the_picker_with_the_library() {
    let app = app();
    let first = current(&app);
    let other = others(&app, &first.id).into_iter().next().expect("a second pattern in the library");
    let (mut h, _) = dialog(app, "customPattern");
    assert_eq!(h.query_all_by_label(&other.name).count(), 0, "{}: not shown before the picker opens", other.name);
    h.query_all_by_label("Custom Pattern").find(|n| n.accesskit_node().role() == Role::ComboBox).expect("the swatch").click();
    h.run_steps(4);
    assert!(h.query_all_by_label(&other.name).count() > 0, "{}: the picker lists the library", other.name);
}

#[test]
fn ok_converts_with_the_pattern_picked_in_the_dialog() {
    let app = app();
    let selected = current(&app);
    let picked = others(&app, &selected.id).into_iter().next().expect("a second pattern in the library");

    // The same document converted by the command with each pattern, to compare against.
    let by_command = |pattern: &str| {
        let mut app = self::app();
        app.run(COMMAND, json!({"method": "customPattern", "pattern": pattern, "resolution": 72})).unwrap();
        pixels(&app)
    };
    let (with_picked, with_selected) = (by_command(&picked.id), by_command(&selected.id));
    assert_ne!(with_picked, with_selected, "the two patterns dither the ramp differently");

    let (mut h, id) = dialog(app, "customPattern");
    set(&mut h, id, "pattern", json!(picked.id));
    assert_eq!(swatch(&h), Some((picked.name.clone(), false)), "the swatch shows the picked pattern");
    let ctx = h.state().ctx().clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let app = h.state();
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_color::ColorMode::Bitmap, "converted");
    assert_eq!(current(app).id, selected.id, "the Patterns panel keeps its selection");
    assert!(pixels(app) == with_picked, "OK converts with the pattern picked in the dialog, not the panel's");
}
