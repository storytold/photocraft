//! #26009: under Units & Rulers > Point/Pica Size "Traditional" the type controls show and take points of 72.27 to the
//! inch, while the layer keeps PostScript points: in the Type options bar, the Character panel and the contextual task bar.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::text::CharStyle;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

/// The contextual task bar's size field.
const TASK_BAR: &str = "Size";
/// PostScript points in a traditional point.
const TRADITIONAL: f32 = 72.0 / 72.27;

/// The fields that share an app: the options bar's and the Character panel's, and the task bar's.
const SIZE_FIELDS_BY_APP: [&[&str]; 2] = [&["Set font size", "Font size"], &[TASK_BAR]];

/// A selected 24 pt type layer (its id) with 30 pt leading, 300 ppi, under the controls that have `field`: the whole app
/// for the task bar, which stands on the canvas, else the options bar and the Character panel.
fn controls(field: &str) -> (Harness<'static, Box<PhotocraftApp>>, u64) {
    let _ = photocraft_text::shared();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 300})).unwrap();
    app.sync_views();
    let id = app.run("type.create", json!({"text": "Abc", "size": 24, "x": 40, "y": 200})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": id, "leading": 30})).unwrap();
    app.ui.tool = Tool::Type;
    if field == TASK_BAR {
        app.ui.panels.context_task_bar = true;
        let mut h = app_harness(app);
        h.run_steps(4);
        return (h, id);
    }
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 1400.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            super::options_bar(app, ui);
            ui.scope(|ui| {
                ui.set_width(340.0);
                super::character_panel(app, ui, false);
            });
        },
        app,
    );
    h.run_steps(4);
    (h, id)
}

fn prefer(h: &mut Harness<'static, Box<PhotocraftApp>>, path: &str, value: &str) {
    h.state_mut().run("prefs.set", json!({"path": format!("unitsAndRulers.{path}"), "value": value})).unwrap();
    h.run_steps(3);
}

/// The text field `name` shows, with a dot as the decimal mark.
fn shown(h: &Harness<'static, Box<PhotocraftApp>>, name: &str) -> String {
    h.get_by_role_and_label(Role::SpinButton, name).value().unwrap_or_default().replace(',', ".")
}

fn type_into(h: &mut Harness<'static, Box<PhotocraftApp>>, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    enter(h, text);
}

/// Replaces the text of the focused field with `text` and commits it.
fn enter(h: &mut Harness<'static, Box<PhotocraftApp>>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn style(h: &Harness<'static, Box<PhotocraftApp>>, id: u64) -> CharStyle {
    let doc = &h.state().session.active().unwrap().doc;
    super::text_layer(doc, photocraft_doc::LayerId(id)).unwrap().char_runs()[0].style.clone()
}

/// Whether `text` reads `whole` without a fraction ("24 pt").
fn reads_whole(text: &str, whole: &str) -> bool {
    text.starts_with(whole) && !text.contains('.')
}

#[test]
fn a_postscript_size_reads_in_traditional_points_and_the_layer_keeps_it() {
    let mut same = Vec::new();
    for names in SIZE_FIELDS_BY_APP {
        let (mut h, id) = controls(names[0]);
        for name in names {
            assert!(reads_whole(&shown(&h, name), "24"), "{name}: {}", shown(&h, name));
        }
        let before = style(&h, id);
        prefer(&mut h, "pointSize", "traditional");
        for name in names {
            assert!(shown(&h, name).starts_with("24.09"), "{name}: {}", shown(&h, name));
        }
        assert_eq!(style(&h, id), before, "{names:?}: only the readout changes");
        if names[0] != TASK_BAR {
            assert!(shown(&h, "Leading").starts_with("30.11"), "leading follows the same factor: {}", shown(&h, "Leading"));
        }
        // A size whose traditional points have more than two decimals (25 pt is 25.09375) reads the same in all three controls.
        h.state_mut().run("type.setStyle", json!({"layer": id, "size": 25, "leading": 30})).unwrap();
        h.run_steps(3);
        same.extend(names.iter().map(|name| shown(&h, name)));
    }
    assert!(same[0].starts_with("25.09") && !same[0].starts_with("25.094") && same.iter().all(|reads| *reads == same[0]), "{same:?}");
}

#[test]
fn a_typed_size_and_leading_store_traditional_points() {
    for names in SIZE_FIELDS_BY_APP {
        let (mut h, id) = controls(names[0]);
        prefer(&mut h, "pointSize", "traditional");
        // A number of its own for each field, so the second one's entry is a change too.
        for (name, typed) in names.iter().zip([36_u8, 48]) {
            type_into(&mut h, name, &typed.to_string());
            let size = style(&h, id).size_pt;
            // The options bar stores its sizes to two decimals (#28398): half a hundredth off at most.
            let off = if *name == "Set font size" { 5.1e-3 } else { 1e-3 };
            assert!((size - f32::from(typed) * TRADITIONAL).abs() < off, "{name}: {size}");
            assert!(reads_whole(&shown(&h, name), &typed.to_string()), "{name} reads what was typed: {}", shown(&h, name));
        }
        if names[0] != TASK_BAR {
            type_into(&mut h, "Leading", "60");
            type_into(&mut h, "Baseline shift", "10");
            let style = style(&h, id);
            assert!(style.leading_pt.is_some_and(|leading| (leading - 60.0 * TRADITIONAL).abs() < 1e-3), "{:?}", style.leading_pt);
            assert!((style.baseline_shift_pt - 10.0 * TRADITIONAL).abs() < 1e-3, "{}", style.baseline_shift_pt);
        }
    }
}

/// The Leading field in the task bar's More text options is the task bar's own, not the Character panel's.
#[test]
fn the_task_bar_leading_reads_and_stores_traditional_points() {
    let (mut h, id) = controls(TASK_BAR);
    prefer(&mut h, "pointSize", "traditional");
    h.get_by_role_and_label(Role::Button, "More text options").click();
    h.run_steps(4);
    // The Character panel has a field of the same name, so only the popover's is asked for.
    let reads = h.get_by_role_and_label(Role::Dialog, "More text options").get_by_role_and_label(Role::SpinButton, "Leading").value().unwrap_or_default();
    assert!(reads.replace(',', ".").starts_with("30.11"), "{reads}");
    h.get_by_role_and_label(Role::Dialog, "More text options").get_by_role_and_label(Role::SpinButton, "Leading").click();
    h.run_steps(2);
    enter(&mut h, "48");
    let leading = style(&h, id).leading_pt;
    assert!(leading.is_some_and(|leading| (leading - 48.0 * TRADITIONAL).abs() < 1e-3), "{leading:?}");
}

#[test]
fn pixels_and_millimetres_read_the_same_at_either_point_size() {
    for names in [&["Set font size", "Font size", "Leading"][..], &[TASK_BAR]] {
        let (mut h, _) = controls(names[0]);
        let read = |h: &Harness<'static, Box<PhotocraftApp>>| names.iter().map(|name| shown(h, name)).collect::<Vec<_>>();
        let mut last = read(&h);
        for unit in ["pixels", "mm"] {
            prefer(&mut h, "pointSize", "postScript");
            prefer(&mut h, "typeUnits", unit);
            let before = read(&h);
            assert!(before.iter().zip(&last).all(|(now, last)| now != last), "the fields change to {unit}: {before:?}");
            prefer(&mut h, "pointSize", "traditional");
            assert_eq!(read(&h), before, "{names:?} in {unit}");
            last = before;
        }
    }
}
