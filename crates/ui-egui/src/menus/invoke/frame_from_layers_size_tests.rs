//! #30562: the Frame from Layers dialog takes 4 to 32000 px for Width and Height (a value outside is clamped when the
//! field is left) and reads `in`, `cm` and `%` (of the layers' bounds) at the document's resolution, as Convert to Frame does.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

const CMD: &str = "layer.new.frameFromLayers";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 600 x 400 px, 72 ppi document with an 80 x 60 pixel layer selected, and the Frame from Layers dialog open.
fn dialog() -> (H, DialogId) {
    dialog_on((600, 400), [200, 60, 80, 60])
}

/// A `size` document at 72 ppi with a pixel layer of `rect` (`[x, y, w, h]`) selected, and the dialog open.
fn dialog_on(size: (u32, u32), rect: [i32; 4]) -> (H, DialogId) {
    let mut app = app_on(size, rect);
    let reply = super::frame_from_layers_dialog(&mut app, CMD, &Value::Null).unwrap();
    harness_of(app, &reply)
}

/// A `size` document at 72 ppi with a pixel layer of `rect` (`[x, y, w, h]`) selected.
fn app_on(size: (u32, u32), rect: [i32; 4]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": size.0, "height": size.1})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": rect, "fill": "#e07020"})).unwrap();
    app.run("layer.rasterize.shape", json!({})).unwrap();
    app
}

/// A harness running `app`, and the id of the dialog `reply` names.
fn harness_of(app: Box<PhotocraftApp>, reply: &Value) -> (H, DialogId) {
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let id = h
        .state()
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .map(|d| d.id)
        .find(|id| reply["dialog"] == json!(id.value().to_string()))
        .expect("the dialog is open");
    (h, id)
}

fn number(h: &H, id: DialogId, key: &str) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|d| d.fields().number(key))
}

/// Types `text` into the number field labelled `name` and leaves it with Tab.
fn type_and_tab(h: &mut H, name: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field"))
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

#[test]
fn opens_at_the_layers_bounds() {
    let (h, id) = dialog();
    assert_eq!((number(&h, id, "width"), number(&h, id, "height")), (Some(80.0), Some(60.0)));
}

#[test]
fn width_and_height_clamp_to_4_to_32000() {
    // (field, key, typed, kept)
    for (name, key, typed, kept) in [
        ("Width", "width", "2", 4.0),
        ("Height", "height", "-5", 4.0),
        ("Width", "width", "99999", 32_000.0),
        ("Height", "height", "640", 640.0),
        // Text that is no size is the smallest frame, as in Convert to Frame.
        ("Width", "width", "abc", 4.0),
    ] {
        let (mut h, id) = dialog();
        type_and_tab(&mut h, name, typed);
        assert_eq!(number(&h, id, key), Some(kept), "{name} {typed}");
    }
}

#[test]
fn units_convert_at_the_document_resolution_and_percent_of_the_layers() {
    // 72 ppi: 1 in = 72 px, 3 cm = 85.04 px kept as 85; 50 % of the 80 px wide bounds is 40 px, of the 60 px height 30 px.
    for (name, key, typed, kept) in [
        ("Width", "width", "1 in", 72.0),
        ("Height", "height", "3 cm", (3.0_f64 / 2.54 * 72.0).round()),
        ("Width", "width", "50%", 40.0),
        ("Height", "height", "50%", 30.0),
    ] {
        let (mut h, id) = dialog();
        type_and_tab(&mut h, name, typed);
        let got = number(&h, id, key).unwrap();
        assert!((got - kept).abs() < 1e-6, "{name} {typed}: {got}, not {kept}");
    }
}

#[test]
fn ok_sends_the_typed_size_and_a_size_left_unchanged_is_not_sent() {
    let (mut h, id) = dialog();
    let params = |h: &H| {
        let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()).unwrap();
        crate::dialogs::filter_dialog::command_params(CMD, &fields)
    };
    type_and_tab(&mut h, "Width", "1 in");
    assert_eq!(params(&h)["width"], json!(72.0));
    // Height was left at the bounds: the confirmed step drops it (#21724).
    let sent = crate::dialogs::filter_dialog::without_unchanged_frame_size(h.state(), CMD, params(&h));
    assert_eq!((sent.get("width"), sent.get("height")), (Some(&json!(72.0)), None));
}

#[test]
fn bounds_outside_4_to_32000_open_clamped_and_ok_without_edits_sends_no_size() {
    // A line 200 x 2 px, and one 33000 x 2 px: the fields show the bounds clamped to the range, and a size left there
    // is not sent, so the frame keeps the layers' real size.
    for (size, rect, shown) in [((600, 400), [100, 100, 200, 2], (200.0, 4.0)), ((33_000, 10), [0, 4, 33_000, 2], (32_000.0, 4.0))] {
        let (h, id) = dialog_on(size, rect);
        assert_eq!((number(&h, id, "width"), number(&h, id, "height")), (Some(shown.0), Some(shown.1)), "{rect:?}");
        let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()).unwrap();
        let params = crate::dialogs::filter_dialog::command_params(CMD, &fields);
        let sent = crate::dialogs::filter_dialog::without_unchanged_frame_size(h.state(), CMD, params);
        assert_eq!((sent.get("width"), sent.get("height")), (None, None), "{rect:?}: {sent}");
    }
}

#[test]
fn percent_reads_the_bounds_of_the_layer_the_request_names() {
    // Layer "Rect" is 80 x 60, the selected layer is 120 x 60: the dialog opens at Rect's bounds and `%` reads them too.
    let mut app = app_on((600, 400), [200, 60, 80, 60]);
    app.run("layer.setProps", json!({"name": "Rect"})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [300, 200, 120, 60], "fill": "#2040e0"})).unwrap();
    app.run("layer.rasterize.shape", json!({})).unwrap();
    let reply = super::frame_from_layers_dialog(&mut app, CMD, &json!({"layer": {"name": "Rect"}})).unwrap();
    let (mut h, id) = harness_of(app, &reply);
    assert_eq!((number(&h, id, "width"), number(&h, id, "height")), (Some(80.0), Some(60.0)));
    type_and_tab(&mut h, "Width", "50%");
    assert_eq!(number(&h, id, "width"), Some(40.0));
    type_and_tab(&mut h, "Height", "50%");
    assert_eq!(number(&h, id, "height"), Some(30.0));
}

#[test]
fn a_recorded_size_outside_4_to_32000_is_sent_when_the_editor_is_confirmed_untouched() {
    let mut app = app_on((600, 400), [200, 60, 80, 60]);
    let step = json!({"width": 50_000, "height": 2});
    let dialog = crate::panels::actions::open_recorded_editor(&mut app, CMD, &step).unwrap();
    let (h, id) = harness_of(app, &json!({"dialog": dialog.value().to_string()}));
    assert_eq!((number(&h, id, "width"), number(&h, id, "height")), (Some(50_000.0), Some(2.0)));
    // What OK sends: the recorded size, not the row's default or the layers' bounds.
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()).unwrap();
    let params = crate::dialogs::filter_dialog::command_params(CMD, &fields);
    let sent = crate::dialogs::filter_dialog::without_unchanged_frame_size(h.state(), CMD, params);
    assert_eq!((sent["width"].as_f64(), sent["height"].as_f64()), (Some(50_000.0), Some(2.0)), "{sent}");
}

#[test]
fn a_recorded_step_reads_percent_of_the_layer_it_names() {
    // The step frames the 80 x 60 layer while the 120 x 60 one is selected: the step editor's `%` reads the named layer.
    let mut app = app_on((600, 400), [200, 60, 80, 60]);
    let named = app.session.active().unwrap().active_layer.unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [300, 200, 120, 60], "fill": "#2040e0"})).unwrap();
    app.run("layer.rasterize.shape", json!({})).unwrap();
    let dialog = crate::panels::actions::open_recorded_editor(&mut app, CMD, &json!({"layer": named.0, "width": 80, "height": 60})).unwrap();
    let (mut h, id) = harness_of(app, &json!({"dialog": dialog.value().to_string()}));
    type_and_tab(&mut h, "Width", "50%");
    assert_eq!(number(&h, id, "width"), Some(40.0));
}
