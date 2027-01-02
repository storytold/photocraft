//! #26548: Selective Color picks its range with nine round swatches, a radio group named after the ranges, instead of
//! a Colors dropdown. In the dialog and in the Properties panel, a click on a swatch shows that range, and the Cyan,
//! Magenta, Yellow and Black rows then edit that range alone.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::Adjustment;
use serde_json::json;

use super::{app_harness, layer};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "image.adjustments.selectiveColor";
const RANGES: [&str; 9] = ["Reds", "Yellows", "Greens", "Cyans", "Blues", "Magentas", "Whites", "Neutrals", "Blacks"];

/// The range swatches drawn, and whether each is checked, in range order.
fn swatches(h: &H) -> Vec<(String, bool)> {
    RANGES
        .iter()
        .map(|name| {
            let toggled = h.get_by_role_and_label(Role::RadioButton, name).accesskit_node().toggled();
            ((*name).to_owned(), toggled == Some(Toggled::True))
        })
        .collect()
}

fn checked(h: &H) -> Vec<String> {
    swatches(h).into_iter().filter(|(_, on)| *on).map(|(name, _)| name).collect()
}

fn pick(h: &mut H, range: &str) {
    h.get_by_role_and_label(Role::RadioButton, range).click();
    h.run_steps(3);
}

/// Types `value` into the row `name` and leaves the field.
fn type_row(h: &mut H, name: &str, value: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(value.to_owned()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn dialog_harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    crate::adjust_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    h
}

#[test]
fn the_dialog_shows_reds_first_and_edits_the_range_of_the_clicked_swatch() {
    let mut h = dialog_harness();
    assert_eq!(checked(&h), ["Reds"], "Reds is checked on open");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Colors").is_none(), "no Colors dropdown");
    pick(&mut h, "Blues");
    assert_eq!(checked(&h), ["Blues"]);
    type_row(&mut h, "Cyan", "30");
    let params = crate::adjust_dialog::open_params(h.state()).unwrap();
    assert!(params["blues"][0].as_f64().is_some_and(|cyan| cyan > 0.0), "the edit lands in Blues: {params}");
    assert_eq!(params["reds"], json!([0.0, 0.0, 0.0, 0.0]), "Reds keeps its values: {params}");
    pick(&mut h, "Reds");
    let params = crate::adjust_dialog::open_params(h.state()).unwrap();
    assert!(params["blues"][0].as_f64().is_some_and(|cyan| cyan > 0.0), "showing another range keeps Blues: {params}");
}

#[test]
fn the_properties_editor_edits_the_range_of_the_clicked_swatch() {
    let mut h = app_harness("selectiveColor", "rgb", 8);
    h.set_size(vec2(1440.0, 1200.0));
    h.run_steps(3);
    assert_eq!(checked(&h), ["Reds"], "Reds is checked first");
    pick(&mut h, "Blues");
    assert_eq!(checked(&h), ["Blues"]);
    type_row(&mut h, "Cyan", "30");
    let Adjustment::SelectiveColor { adjustments, .. } = layer(&h).1 else { panic!("a Selective Color layer") };
    assert!(adjustments[4][0] > 0.0, "the edit lands in Blues: {adjustments:?}");
    assert_eq!(adjustments[0], [0.0; 4], "Reds keeps its values");
}
