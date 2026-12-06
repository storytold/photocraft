//! #19548: the text colour well of a mixed target. With characters of different colours in the target — the whole
//! type layer while not editing, or the edit selection while editing — the colour request that reaches the picker
//! opens Color Picker (Text Color) at white. One colour in the target keeps today's picker start. OK applies the
//! chosen colour to every targeted character in one history step; Cancel changes nothing.

use crate::app::framework::BuildApp;
use craft::color_ui::ui::{ColorPickerDialog, PickedColor};
use craft::theme::Srgba;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::json;

use super::{PhotocraftApp, options_bar, text_layer};

/// The options bar over `app`: the production bar, so the well's request takes the production routing.
fn bar_harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    // Wait for the font scan: while it runs the bar repaints every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1100.0, 600.0))
        .with_max_steps(64)
        .build_app(
            |ui, app: &mut PhotocraftApp| {
                ui.horizontal(|ui| options_bar(app, ui));
            },
            app,
        );
    h.run_steps(4);
    h
}

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
    app.run("file.new", json!({"width": 640, "height": 320, "background": "transparent"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// A type layer "Hello" in `color`.
fn create(app: &mut PhotocraftApp, color: &str) -> LayerId {
    let layer = app.run("type.create", json!({"text": "Hello", "font": "Inter", "size": 24, "x": 40.0, "y": 60.0, "color": color})).unwrap()["layer"].as_u64().unwrap();
    LayerId(layer)
}

/// Recolours characters `a..b` of layer `id`.
fn recolour(app: &mut PhotocraftApp, id: LayerId, a: usize, b: usize, color: &str) {
    app.run("type.setStyle", json!({"layer": id.0, "range": [a, b], "color": color})).unwrap();
}

fn select(app: &mut PhotocraftApp, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
}

/// The colour of each character run of layer `id`, as 8-bit RGBA.
fn run_colors(app: &PhotocraftApp, id: LayerId) -> Vec<[u8; 4]> {
    let t = text_layer(&app.session.active().unwrap().doc, id).expect("a type layer");
    t.char_runs().iter().map(|r| r.style.color.to_rgba8()).collect()
}

fn history_len(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

/// The open colour picker's dialog id.
fn picker(h: &Harness<'static, Box<PhotocraftApp>>) -> craft::ui::dialog::DialogId {
    h.state().framework.dialogs.stack().top().expect("the colour picker is open")
}

/// Clicks the well, which opens Color Picker (Text Color).
fn click_well(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.get_by_label("Text color").click();
    h.run();
    assert!(h.state().framework.dialogs.stack().top().is_some(), "the colour picker opened");
}

/// The colour the open picker starts at, as hex.
fn opening(h: &Harness<'static, Box<PhotocraftApp>>) -> String {
    let id = picker(h);
    let picked = h.state().framework.dialogs.get_by_id::<ColorPickerDialog>(id).and_then(|d| d.opening()).expect("the picker knows its opening colour");
    crate::color_picker_ui::hex(picked.color.to_rgb_array())
}

/// Picks `color` in the open picker.
fn pick(h: &mut Harness<'static, Box<PhotocraftApp>>, color: &str) {
    let id = picker(h);
    let srgba = Srgba::from_hex(color).expect("a hex colour");
    h.state_mut().framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id).expect("the picker is open").set_color(PickedColor::rgb(srgba));
}

#[test]
fn mixed_colors_in_the_layer_start_the_picker_at_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#ffffff", "a mixed layer opens the picker at white, not at the foreground");
}

#[test]
fn one_color_in_the_layer_keeps_the_picker_start() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    select(&mut app, &[id]);
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#00ff00", "one colour in the target keeps its picker start");
}

#[test]
fn mixed_colors_across_selected_layers_start_the_picker_at_white() {
    let mut app = new_app();
    let a = create(&mut app, "#00ff00");
    let b = create(&mut app, "#0000ff");
    select(&mut app, &[a, b]);
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#ffffff", "the colours differ across the selected type layers");
}

#[test]
fn mixed_colors_in_an_edit_selection_start_the_picker_at_white() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 4,
        anchor: 1,
        session: "mixed-edit".into(),
        created: false,
        mask: false,
    });
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#ffffff", "the selection covers both colours");
}

#[test]
fn one_color_in_an_edit_selection_keeps_the_picker_start() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 5,
        anchor: 2,
        session: "single-edit".into(),
        created: false,
        mask: false,
    });
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#0000ff", "the selection is one colour, so its picker start stays");
}

#[test]
fn mixed_well_ok_recolours_every_targeted_character_in_one_step() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let mut h = bar_harness(app);
    let steps = history_len(&h);
    click_well(&mut h);
    pick(&mut h, "#ff0000");
    let dialog = picker(&h);
    crate::dialogs::testing::confirm(h.state_mut(), dialog).expect("OK is enabled");
    assert_eq!(run_colors(h.state(), id), vec![[0xff, 0x00, 0x00, 0xff]], "every character of the layer takes the picked colour");
    assert_eq!(history_len(&h), steps + 1, "one history step for the whole answer");
}

#[test]
fn mixed_well_cancel_changes_nothing() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    recolour(&mut app, id, 2, 5, "#0000ff");
    select(&mut app, &[id]);
    let before = run_colors(app.as_ref(), id);
    let mut h = bar_harness(app);
    let steps = history_len(&h);
    click_well(&mut h);
    pick(&mut h, "#ff0000");
    let dialog = picker(&h);
    crate::dialogs::testing::cancel(h.state_mut(), dialog).expect("Cancel is enabled");
    assert!(h.state().framework.dialogs.stack().top().is_none(), "the picker closed");
    assert_eq!(run_colors(h.state(), id), before, "Cancel recoloured nothing");
    assert_eq!(history_len(&h), steps, "Cancel wrote no history step");
}

/// A target with no type layer is untouched: the well holds the tool's one colour and the picker still opens on
/// the foreground, which is what `open_color_picker` does without a type target.
#[test]
fn a_non_type_layer_target_is_untouched() {
    let mut app = new_app();
    let id = create(&mut app, "#00ff00");
    let new = app.run("layer.new.layer", json!({})).unwrap();
    let pixel = LayerId(new["layer"].as_u64().unwrap());
    let f = app.session.tools.foreground;
    let foreground = crate::color_picker_ui::hex([f[0], f[1], f[2]]);
    select(&mut app, &[id]);
    let mut h = bar_harness(app);
    click_well(&mut h);
    assert_eq!(opening(&h), "#00ff00", "the selected type layer is one colour");
    let dialog = picker(&h);
    crate::dialogs::testing::cancel(h.state_mut(), dialog).expect("Cancel is enabled");
    select(h.state_mut(), &[pixel]);
    click_well(&mut h);
    assert_eq!(opening(&h), foreground, "with no type target the picker keeps starting at the foreground");
    assert_eq!(run_colors(h.state(), id), vec![[0x00, 0xff, 0x00, 0xff]], "the type layer keeps its colour");
}
