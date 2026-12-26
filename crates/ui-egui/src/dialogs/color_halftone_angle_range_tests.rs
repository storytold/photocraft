//! #27322: Color Halftone's screen angles accept -360..=360 in the dialog; scripts and smart filters keep wider angles.
use crate::PhotocraftApp;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

const CMD: &str = "filter.pixelate.colorHalftone";
type H = Harness<'static, Box<PhotocraftApp>>;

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
fn open() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let id = super::open(&mut app, CMD).unwrap();
    (harness(app), id)
}
fn val(h: &H, id: DialogId, key: &str) -> f64 {
    let f = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(&f).unwrap().get(key).and_then(Value::as_f64).unwrap_or_else(|| panic!("{key} missing"))
}
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}
fn is_channel<'a>(n: &impl NodeT<'a>) -> bool {
    n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with("Channel"))
}
fn focus_channel(h: &mut H, index: usize) {
    let spins: Vec<_> = h.query_all_by_role(Role::SpinButton).filter(is_channel).collect();
    assert_eq!(spins.len(), 4);
    spins[index].click();
    h.run_steps(2);
}
fn type_channel(h: &mut H, index: usize, input: &str) {
    focus_channel(h, index);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(input.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}
#[test]
fn dialog_params_narrow_only_the_four_screen_angles_and_keep_defaults() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let rows = super::params(&mut app, CMD, photocraft_engine::commands::find(CMD).unwrap().params);
    let range = |k: &str| match rows.iter().find(|p| p.key == k).unwrap().kind {
        ParamKind::Range { min, max, default, .. } => (min, max, default),
        ref other => panic!("{k}: {other:?}"),
    };
    assert_eq!(range("maxRadius"), (4.0, 127.0, 8.0));
    for (k, d) in [("channel1", 108.0), ("channel2", 162.0), ("channel3", 90.0), ("channel4", 45.0)] {
        assert_eq!(range(k), (-360.0, 360.0, d), "{k}");
    }
}
#[test]
fn typing_arrows_and_sliders_enforce_360_degree_range() {
    let (mut h, id) = open();
    for (i, key) in ["channel1", "channel2", "channel3", "channel4"].iter().enumerate() {
        for (typed, want) in [("400", 360.0), ("-400", -360.0)] {
            type_channel(&mut h, i, typed);
            assert!(alerts(&h).iter().any(|m| m.contains("between -360") && m.contains("and 360") && m.contains("Closest value inserted")), "{key} {typed}");
            assert_eq!(val(&h, id, key), want, "{key} {typed}");
            while !alerts(&h).is_empty() {
                h.key_press(Key::Enter);
                h.run_steps(4);
            }
        }
    }
    for (typed, want) in [("-10", -10.0), ("45.5", 46.0)] {
        type_channel(&mut h, 0, typed);
        assert_eq!(val(&h, id, "channel1"), want);
    }
    for (start, key, limit) in [("359", Key::ArrowUp, 360.0), ("-359", Key::ArrowDown, -360.0)] {
        type_channel(&mut h, 0, start);
        focus_channel(&mut h, 0);
        for _ in 0..2 {
            h.key_press(key);
            h.run_steps(2);
        }
        assert_eq!(val(&h, id, "channel1"), limit);
    }
    assert!(alerts(&h).is_empty());
    let sliders: Vec<_> = h.query_all_by_role(Role::Slider).filter(is_channel).collect();
    assert_eq!(sliders.len(), 4);
    for s in sliders {
        assert_eq!((s.accesskit_node().min_numeric_value(), s.accesskit_node().max_numeric_value()), (Some(-360.0), Some(360.0)));
    }
}
#[test]
fn script_and_smart_filter_preserve_angles_outside_dialog_range() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(CMD, json!({"maxRadius": 8, "channel1": 400, "channel2": -400})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    // What the script stored, and the target the Layers panel opens the filter with.
    let photocraft_doc::LayerContent::Smart(sm) = &app.session.active().unwrap().doc.layer(layer).unwrap().content else { panic!("expected smart object") };
    let rec = sm.smart_filters[0].params.as_object().unwrap().clone();
    let target = crate::smart_filter_dialog::target(&app, layer, 0).unwrap();
    let id = super::open_smart_edit(&mut app, CMD, &rec, target).unwrap();
    let mut h = harness(app);
    // Only visiting a field that holds a wider angle leaves it alone.
    focus_channel(&mut h, 0);
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_eq!((val(&h, id, "channel1"), val(&h, id, "channel2"), alerts(&h)), (400.0, -400.0, vec![]));
    let ctx = h.ctx.clone();
    // An edit of another row shows that OK writes the filter.
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "maxRadius", json!(9)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("confirm should succeed");
    h.run_steps(4);
    let photocraft_doc::LayerContent::Smart(sm) = &h.state().session.active().unwrap().doc.layer(layer).unwrap().content else {
        panic!("expected smart object")
    };
    let stored = |key: &str| sm.smart_filters[0].params[key].as_f64();
    assert_eq!((stored("maxRadius"), stored("channel1"), stored("channel2")), (Some(9.0), Some(400.0), Some(-400.0)));
}
#[test]
fn recorded_step_preserves_angle_outside_dialog_range() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let rec = json!({"maxRadius": 8, "channel1": 400, "channel2": -400, "channel3": 90, "channel4": 45});
    let start = app.session.journal.len();
    let id = crate::panels::actions::open_recorded_editor(&mut app, CMD, &rec).unwrap();
    let mut h = harness(app);
    assert_eq!((val(&h, id, "channel1"), val(&h, id, "channel2")), (400.0, -400.0));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("confirm should succeed");
    h.run_steps(4);
    let sent = h.state().session.journal[start..].iter().find(|(cmd, _)| cmd == CMD).expect("command journaled");
    assert_eq!((sent.1["channel1"].as_f64(), sent.1["channel2"].as_f64()), (Some(400.0), Some(-400.0)));
}
