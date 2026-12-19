//! #17324: the Add Frame to Layer dialog of Convert to Frame takes 4 to 32000 px for Width and Height (a
//! value outside is clamped when the field is left) and reads `in`, `cm` and `%` (of the layer's
//! own width or height) at the document's resolution.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const CMD: &str = "layer.frame.convert";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 600 x 400 px, 72 ppi document with an 80 x 60 shape layer at (200, 60), and the dialog open.
fn dialog() -> (H, craft::ui::dialog::DialogId, u64) {
    opened_by(|app, _| super::frame_convert_dialog(app, CMD).unwrap()["dialog"].clone())
}

/// The same document with the dialog `open` opens for its layer, which replies the dialog's id.
fn opened_by(open: impl FnOnce(&mut PhotocraftApp, u64) -> serde_json::Value) -> (H, craft::ui::dialog::DialogId, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    let layer = app.run("shape.create", json!({"kind": "rect", "rect": [200, 60, 80, 60], "fill": "#e07020"})).unwrap()["layer"].as_u64().unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    // Frames first: a dialog reads the number format when it opens, and before the first frame that is the machine's.
    h.run_steps(2);
    let reply = json!({"dialog": open(h.state_mut(), layer)});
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
    (h, id, layer)
}

fn number(h: &H, id: craft::ui::dialog::DialogId, key: &str) -> Option<f64> {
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
fn opens_at_the_layers_size() {
    let (h, id, layer) = dialog();
    assert_eq!((number(&h, id, "width"), number(&h, id, "height")), (Some(80.0), Some(60.0)));
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    assert!(
        matches!(fields.get("layer"), Some(craft::ui::patterns::form_dialogs::FieldValue::Json(v)) if *v == json!(layer)),
        "the layer is the dialog's target"
    );
}

#[test]
fn width_and_height_clamp_to_4_to_32000() {
    // (field, key, typed, kept)
    for (name, key, typed, kept) in
        [("Width", "width", "999999", 32_000.0), ("Width", "width", "0", 4.0), ("Height", "height", "-5", 4.0), ("Height", "height", "640", 640.0)]
    {
        let (mut h, id, _) = dialog();
        type_and_tab(&mut h, name, typed);
        assert_eq!(number(&h, id, key), Some(kept), "{name} {typed}");
    }
}

#[test]
fn units_convert_at_the_document_resolution_and_percent_of_the_layer() {
    // 72 ppi: 2 in = 144 px, 3 cm = 85.04 px, kept as the whole 85 px (#18316); 50 % of the 80 px wide layer is
    // 40 px and of its 60 px height 30 px.
    for (name, key, typed, kept) in [
        ("Width", "width", "2 in", 144.0),
        ("Height", "height", "3 cm", (3.0_f64 / 2.54 * 72.0).round()),
        ("Width", "width", "50%", 40.0),
        ("Height", "height", "50%", 30.0),
    ] {
        let (mut h, id, _) = dialog();
        type_and_tab(&mut h, name, typed);
        let got = number(&h, id, key).unwrap();
        assert!((got - kept).abs() < 1e-6, "{name} {typed}: {got}, not {kept}");
    }
}

#[test]
fn ok_converts_the_layer_at_the_typed_size() {
    let (mut h, id, layer) = dialog();
    type_and_tab(&mut h, "Width", "2 in");
    let result = h.state_mut().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()).unwrap();
    let params = crate::dialogs::filter_dialog::command_params(CMD, &result);
    assert_eq!(params["width"], json!(144.0));
    h.state_mut().run(CMD, params).unwrap();
    let st = h.state().session.active().unwrap();
    let frame = st.doc.layer(photocraft_doc::LayerId(layer)).unwrap().frame.as_ref().unwrap().transform.m;
    assert_eq!((frame[0], frame[3]), (144.0, 60.0));
}

/// #20578: a recorded step's editor (action playback and Record Again) opens the same Width and
/// Height as the menu: they clamp to 4 to 32000 px and read `in` and `%` of the layer.
#[test]
fn recorded_step_editor_takes_the_menu_dialogs_range_and_units() {
    let recorded = |app: &mut PhotocraftApp, layer: u64| {
        let step = json!({"layer": layer, "name": "Frame", "width": 80, "height": 60});
        let id = crate::panels::actions::open_recorded_editor(app, CMD, &step).unwrap();
        json!(id.value().to_string())
    };
    for (name, key, typed, kept) in
        [("Width", "width", "999999", 32_000.0), ("Height", "height", "1", 4.0), ("Width", "width", "2 in", 144.0), ("Height", "height", "50%", 30.0)]
    {
        let (mut h, id, _) = opened_by(recorded);
        let before = number(&h, id, key).unwrap();
        type_and_tab(&mut h, name, typed);
        let got = number(&h, id, key).unwrap();
        assert!((got - kept).abs() < 1e-6 && got != before, "{name} {typed}: {got}, not {kept}");
    }
}

/// #20578: a recorded step that names a layer other than the active one reads Height's `%` of the
/// layer it converts (60 px high), not of the taller active layer.
#[test]
fn recorded_step_reads_percent_of_its_own_layer() {
    let recorded = |app: &mut PhotocraftApp, layer: u64| {
        app.run("shape.create", json!({"kind": "rect", "rect": [0, 0, 200, 200], "fill": "#2070e0"})).unwrap();
        let step = json!({"layer": layer, "name": "Frame", "width": 80, "height": 60});
        let id = crate::panels::actions::open_recorded_editor(app, CMD, &step).unwrap();
        json!(id.value().to_string())
    };
    let (mut h, id, _) = opened_by(recorded);
    type_and_tab(&mut h, "Height", "50%");
    assert_eq!(number(&h, id, "height"), Some(30.0), "half of the recorded layer's 60 px");
}

/// With no active layer, the size fields still read `in` at the document's resolution rather
/// than at 72 ppi.
#[test]
fn without_an_active_layer_inches_read_the_documents_resolution() {
    let recorded = |app: &mut PhotocraftApp, _| {
        app.session
            .edit("ppi", |doc, _| {
                doc.resolution_dpi = 300.0;
                Ok(())
            })
            .unwrap();
        app.run("select.deselectLayers", json!({})).unwrap();
        let step = json!({"name": "Frame", "width": 80, "height": 60});
        let id = crate::panels::actions::open_recorded_editor(app, CMD, &step).unwrap();
        json!(id.value().to_string())
    };
    let (mut h, id, _) = opened_by(recorded);
    type_and_tab(&mut h, "Width", "2 in");
    assert_eq!(number(&h, id, "width"), Some(600.0), "2 in at 300 ppi");
}

/// The dialogs open over the document: the Add Frame to Layer dialog and any alert it raised.
fn open_dialogs(h: &H) -> usize {
    h.state().framework.dialogs.open_dialogs().len()
}

/// #18316: text that is no size becomes the smallest frame, 4 px, and no alert opens.
#[test]
fn text_that_is_no_size_becomes_4_px_without_an_alert() {
    for (name, key) in [("Width", "width"), ("Height", "height")] {
        let (mut h, id, _) = dialog();
        let before = open_dialogs(&h);
        type_and_tab(&mut h, name, "abc");
        assert_eq!(number(&h, id, key), Some(*super::FRAME_SIZE.start()), "{name} abc");
        assert_eq!(open_dialogs(&h), before, "{name} abc: no alert opened");
    }
}

/// #18316: a size with a fraction, typed or taken from another unit, is kept as a whole number of pixels, so the
/// frame OK makes is too.
#[test]
fn sizes_round_to_whole_pixels() {
    for (name, key, typed, kept) in [("Width", "width", "10.6", 11.0), ("Width", "width", "10.4", 10.0), ("Height", "height", "3 cm", 85.0)] {
        let (mut h, id, _) = dialog();
        type_and_tab(&mut h, name, typed);
        let got = number(&h, id, key).unwrap();
        assert_eq!(got.fract(), 0.0, "{name} {typed}: {got} is a whole number");
        assert_eq!(got, kept, "{name} {typed}");
    }
    let (mut h, id, layer) = dialog();
    type_and_tab(&mut h, "Height", "3 cm");
    let result = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|d| d.fields().clone()).unwrap();
    h.state_mut().run(CMD, crate::dialogs::filter_dialog::command_params(CMD, &result)).unwrap();
    let st = h.state().session.active().unwrap();
    let frame = st.doc.layer(photocraft_doc::LayerId(layer)).unwrap().frame.as_ref().unwrap().transform.m;
    assert_eq!(frame[3].fract(), 0.0, "the frame's height {} is whole pixels", frame[3]);
}

/// #18316: where the decimal mark is a comma, `10,6` is 10.6 px kept as 11, and `10.6` is no size, so 4 px.
#[test]
fn a_decimal_comma_locale_reads_its_own_mark() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use craft::host::{AppInfo, Host};
    use craft::i18n::{Digits, I18n, Region};
    use craft::ui::testing::Fixture;
    use egui::{Key, Modifiers};

    for (typed, kept) in [("10,6", 11.0), ("10.6", *super::FRAME_SIZE.start())] {
        let slot: Rc<RefCell<Option<Box<PhotocraftApp>>>> = Rc::default();
        let shown = Rc::clone(&slot);
        // The fixture owns its format; changing a process-global catalog would race other tests.
        let (i18n, _) = I18n::new(&[], &["en"]);
        i18n.set_region(&Region::from_tag("de-DE"), Digits::Latin);
        let host = Host::builder(AppInfo { id: "photocraft-frame-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
        let mut f = Fixture::new(move |ui| {
            if let Some(app) = shown.borrow_mut().as_mut() {
                crate::i18n::with_language(crate::i18n::Lang::EN, || crate::dialogs::run(app, ui));
            }
        });
        f.host(Arc::new(host)).room(egui::vec2(1200.0, 900.0)).settle();
        let mut app = PhotocraftApp::with_context(f.ctx().clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [200, 60, 80, 60], "fill": "#e07020"})).unwrap();
        let reply = super::frame_convert_dialog(&mut app, CMD).unwrap();
        let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| reply["dialog"] == json!(id.value().to_string())).unwrap();
        *slot.borrow_mut() = Some(app);
        f.settle();
        let width = f
            .by_role(craft::ui::contract::Role::SPIN_BUTTON)
            .into_iter()
            .find(|n| f.tree().name_of(n.node).is_some_and(|name| name.trim_end_matches(':') == "Width"))
            .expect("the Width field");
        f.click(&width).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Tab, Modifiers::NONE).settle();
        let got = slot.borrow().as_ref().and_then(|app| app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|d| d.fields().number("width")));
        assert_eq!(got, Some(kept), "de-DE {typed}");
    }
}
