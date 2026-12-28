//! #27321: Filter > Pixelate > Color Halftone names its fields as the reference does: "Max. Radius" in pixels, then a
//! "Screen Angles (Degrees)" heading over "Channel 1" to "Channel 4". The parameter names and values stay.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use super::{COLOR_HALFTONE, command_params, open, open_smart_edit};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const FIELDS: [&str; 5] = ["Max. Radius", "Channel 1", "Channel 2", "Channel 3", "Channel 4"];
const HEADING: &str = "Screen Angles (Degrees)";

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, a: &mut Box<PhotocraftApp>| crate::dialogs::run(a, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app
}

/// The parameter fields' names from the top, and where the heading sits among them.
fn layout(h: &H) -> (Vec<String>, Vec<f32>, f32) {
    let mut fields: Vec<(f32, String)> = h
        .query_all_by_role(Role::SpinButton)
        .map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_owned()))
        // The preview's zoom field is no parameter row.
        .filter(|(_, name)| name != "Zoom")
        .collect();
    fields.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The heading shows as the section's group and its title text: either one gives its place.
    let heading = h.query_all_by_label(HEADING).map(|n| n.rect().top()).fold(f32::INFINITY, f32::min);
    assert!(heading.is_finite(), "the dialog shows the {HEADING} heading");
    (fields.iter().map(|f| f.1.clone()).collect(), fields.iter().map(|f| f.0).collect(), heading)
}

fn assert_texts(h: &H, what: &str) {
    let (names, tops, heading) = layout(h);
    assert_eq!(names, FIELDS, "{what}: the fields from the top");
    assert!(tops[0] < heading && heading < tops[1], "{what}: the heading sits between Max. Radius and Channel 1: {tops:?} {heading}");
}

#[test]
fn the_dialog_names_its_fields_under_a_screen_angles_heading() {
    let mut app = app();
    let id = open(&mut app, COLOR_HALFTONE).unwrap();
    let h = harness(app);
    assert_texts(&h, "dialog");
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    let sent = command_params(COLOR_HALFTONE, &fields);
    assert_eq!(sent, json!({"maxRadius": 8.0, "channel1": 108.0, "channel2": 162.0, "channel3": 90.0, "channel4": 45.0}), "the parameters stay");
}

#[test]
fn a_smart_filter_s_dialog_shows_the_same_texts() {
    let mut app = app();
    let recorded: Map<String, Value> = json!({"maxRadius": 12, "channel1": 10, "channel2": 20, "channel3": 30, "channel4": 40}).as_object().unwrap().clone();
    let id: DialogId = open_smart_edit(&mut app, COLOR_HALFTONE, &recorded, Value::Null).unwrap();
    let h = harness(app);
    assert_texts(&h, "smart filter");
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    assert_eq!(command_params(COLOR_HALFTONE, &fields)["channel2"], json!(20.0), "with the filter's own values");
}

#[test]
fn the_texts_are_translated() {
    let catalog = "\tMax. Radius\tRayon max.\n\tScreen Angles (Degrees)\tAngles de trame (degrés)\n\tChannel 1\tCouche 1\n\
        \tChannel 2\tCouche 2\n\tChannel 3\tCouche 3\n\tChannel 4\tCouche 4\n";
    let labels = crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), || {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let spec = photocraft_engine::commands::find(COLOR_HALFTONE).unwrap();
        super::params(&mut app, COLOR_HALFTONE, spec.params).iter().map(|p| p.label.as_str().to_owned()).collect::<Vec<_>>()
    });
    assert_eq!(labels, ["Rayon max.", "Angles de trame (degrés)", "Couche 1", "Couche 2", "Couche 3", "Couche 4"]);
}
