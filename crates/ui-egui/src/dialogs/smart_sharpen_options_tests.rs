//! #32022 and #32024: Smart Sharpen's settings menu (Use Legacy, More Accurate) and its Shadows / Highlights section in
//! the dialog. A stored filter or step without the settings is the newer variant without fades and opens as that.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamKind};
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::smart_sharpen::{MORE_ACCURATE, Setting, TONES, TONES_OPEN, USE_LEGACY, menu_rows, pick};
use super::{command_params, open_smart_edit, params};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::top;

type H = Harness<'static, Box<PhotocraftApp>>;

const SMART_SHARPEN: &str = "filter.sharpen.smartSharpen";

/// The whole app on a document with a dark edge (levels 20 and 60) down its middle.
fn app() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 1400.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        app.run("edit.fill", json!({"color": "#3c3c3c"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 64})).unwrap();
        app.run("edit.fill", json!({"color": "#141414"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app
    });
    h.run_steps(3);
    h
}

/// Smart Sharpen's dialog, opened from the menu.
fn dialog(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, SMART_SHARPEN, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    id
}

fn fields(h: &H, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields().clone()
}

fn sent(h: &H, id: DialogId) -> Value {
    command_params(SMART_SHARPEN, &fields(h, id))
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let done = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value);
    h.run_steps(3);
    done
}

fn confirm(h: &mut H, id: DialogId) {
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
}

fn cancel(h: &mut H, id: DialogId) {
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
}

fn rows(h: &mut H) -> Vec<Param> {
    let spec = photocraft_engine::commands::find(SMART_SHARPEN).unwrap();
    crate::i18n::with_language(crate::i18n::Lang::EN, || params(h.state_mut(), SMART_SHARPEN, spec.params))
}

fn row<'a>(rows: &'a [Param], key: &str) -> &'a Param {
    rows.iter().find(|p| p.key == key).unwrap_or_else(|| panic!("a {key} row"))
}

fn pixels(h: &H) -> Vec<f32> {
    let st = h.state().session.active().unwrap();
    st.doc.layers[0].surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 64, 64))
}

/// The picture after a dialog run with `values` set, Lens Blur at 100 % and 3 px.
fn run_with(values: &[(&str, Value)]) -> Vec<f32> {
    let mut h = app();
    let id = dialog(&mut h);
    for (key, value) in [("remove", json!("lensBlur")), ("amount", json!(100)), ("radius", json!(3)), ("reduceNoise", json!(0))] {
        set(&mut h, id, key, value).unwrap();
    }
    // The section's rows take values while it is open.
    set(&mut h, id, TONES_OPEN, json!(true)).unwrap();
    for (key, value) in values {
        set(&mut h, id, key, value.clone()).unwrap();
    }
    confirm(&mut h, id);
    pixels(&h)
}

/// How far `pixels` are from the edge the document started with, summed.
fn halo(pixels: &[f32]) -> f32 {
    pixels.as_chunks::<4>().0.iter().enumerate().map(|(i, px)| (px[0] - if i % 64 < 32 { 20.0 / 255.0 } else { 60.0 / 255.0 }).abs()).sum()
}

/// The open menu's row with `label`.
fn item<'a>(h: &'a H, label: &'a str) -> egui_kittest::Node<'a> {
    [Role::MenuItemCheckBox, Role::MenuItem]
        .into_iter()
        .find_map(|role| h.query_by_role_and_label(role, label))
        .unwrap_or_else(|| panic!("a {label} menu item"))
}

#[test]
fn the_section_has_six_whole_number_settings_and_is_closed_at_first() {
    let mut h = app();
    let rows = rows(&mut h);
    let wanted = [("Fade Amount", 0.0, 100.0, 0.0), ("Tonal Width", 0.0, 100.0, 50.0), ("Radius", 1.0, 100.0, 1.0)];
    for (at, (key, _)) in TONES.iter().enumerate() {
        let p = row(&rows, key);
        let (label, low, high, start) = wanted[at % 3];
        assert_eq!(p.label.as_str(), label, "{key}");
        assert!(matches!(p.kind, ParamKind::Range { min, max, default, .. } if (min, max, default) == (low, high, start)), "{key}: {:?}", p.kind);
    }
    // Below Remove and its Angle, the Shadows half first, each half under its name.
    let order: Vec<&str> = rows.iter().map(|p| p.key.as_str()).skip_while(|k| *k != "remove").filter(|k| !["useLegacy", "moreAccurate"].contains(k)).collect();
    assert_eq!(
        order,
        [
            "remove",
            "angle",
            TONES_OPEN,
            "__smartSharpenShadows",
            "shadowFade",
            "shadowWidth",
            "shadowRadius",
            "__smartSharpenHighlights",
            "highlightFade",
            "highlightWidth",
            "highlightRadius"
        ]
    );

    let id = dialog(&mut h);
    let opened = fields(&h, id);
    assert_eq!(opened.bool(TONES_OPEN), Some(false), "closed at first");
    for (key, _) in TONES {
        assert!(!row(&rows, key).visible(&opened), "{key} is hidden while the section is closed");
    }
    assert_eq!(h.query_all_by_label("Fade Amount").count(), 0);
    // The hidden rows keep their values, and OK sends all six.
    let goes = sent(&h, id);
    let six: Vec<Option<f64>> = TONES.iter().map(|(key, _)| goes[*key].as_f64()).collect();
    assert_eq!(six, [0.0, 50.0, 1.0, 0.0, 50.0, 1.0].map(Some));
    assert!(goes.as_object().unwrap().keys().all(|key| !key.starts_with("__")), "{goes}");

    // A click on the disclosure opens it, and the rows show.
    h.get_by_role_and_label(Role::Button, "Shadows / Highlights").click();
    h.run_steps(4);
    let opened = fields(&h, id);
    assert_eq!(opened.bool(TONES_OPEN), Some(true));
    for (key, _) in TONES {
        assert!(row(&rows, key).visible(&opened), "{key}");
    }
    assert!(h.query_all_by_label("Fade Amount").count() > 0, "the rows are drawn");
    // Whole numbers within the ranges; what lies outside is refused.
    set(&mut h, id, "shadowFade", json!(100)).unwrap();
    set(&mut h, id, "highlightRadius", json!(100)).unwrap();
    assert!(set(&mut h, id, "shadowFade", json!(101)).is_err());
    assert!(set(&mut h, id, "shadowRadius", json!(0)).is_err());
    assert!(set(&mut h, id, "highlightWidth", json!(-1)).is_err());
    assert_eq!((sent(&h, id)["shadowFade"].as_f64(), sent(&h, id)["highlightRadius"].as_f64()), (Some(100.0), Some(100.0)));
}

#[test]
fn the_section_keeps_its_open_state_after_cancel_and_after_ok() {
    let mut h = app();
    let id = dialog(&mut h);
    h.get_by_role_and_label(Role::Button, "Shadows / Highlights").click();
    h.run_steps(4);
    assert_eq!(fields(&h, id).bool(TONES_OPEN), Some(true));
    cancel(&mut h, id);
    let id = dialog(&mut h);
    assert_eq!(fields(&h, id).bool(TONES_OPEN), Some(true), "open again after Cancel");
    assert!(h.query_all_by_label("Tonal Width").count() > 0, "the rows are drawn");
    confirm(&mut h, id);
    let id = dialog(&mut h);
    assert_eq!(fields(&h, id).bool(TONES_OPEN), Some(true), "open again after OK");
    // Closed, it stays closed.
    h.get_by_role_and_label(Role::Button, "Shadows / Highlights").click();
    h.run_steps(4);
    assert_eq!(fields(&h, id).bool(TONES_OPEN), Some(false));
    cancel(&mut h, id);
    let id = dialog(&mut h);
    assert_eq!(fields(&h, id).bool(TONES_OPEN), Some(false), "closed again after Cancel");
    assert_eq!(h.query_all_by_label("Tonal Width").count(), 0);
}

/// OK runs the fades the rows show: a Shadows fade shrinks the halo of the dark edge, a Highlights fade of the same
/// width leaves it, and both at 0 are the filter without the section.
#[test]
fn ok_runs_the_fades_the_rows_show() {
    let plain = run_with(&[]);
    let untouched = run_with(&[("shadowWidth", json!(100)), ("highlightRadius", json!(40))]);
    assert!(untouched == plain, "Fade Amounts of 0 change nothing");
    let shadows = run_with(&[("shadowFade", json!(100))]);
    assert!(halo(&shadows) < 0.6 * halo(&plain), "{} of {}", halo(&shadows), halo(&plain));
    let highlights = run_with(&[("highlightFade", json!(100))]);
    assert!(highlights == plain, "the dark edge is out of the Highlights fade's reach");
    let wider = run_with(&[("shadowFade", json!(100)), ("shadowWidth", json!(100))]);
    assert!(halo(&wider) < halo(&shadows));
}

#[test]
fn the_menu_has_use_legacy_and_more_accurate_with_their_checks() {
    let mut h = app();
    let id = dialog(&mut h);
    let opened = fields(&h, id);
    assert_eq!((opened.bool(USE_LEGACY), opened.bool(MORE_ACCURATE)), (Some(false), Some(false)));
    assert_eq!(menu_rows(&opened), [(Setting::UseLegacy, "Use Legacy", false, true), (Setting::MoreAccurate, "More Accurate", false, false)]);
    // The two values have no rows of their own.
    assert!(h.query_by_label("Use Legacy").is_none() && h.query_by_label("More Accurate").is_none());

    // The gear opens the menu: two check items, More Accurate greyed.
    h.get_by_role_and_label(Role::Button, "Smart Sharpen settings").click();
    h.run_steps(4);
    assert!(!item(&h, "Use Legacy").accesskit_node().is_disabled());
    assert!(item(&h, "More Accurate").accesskit_node().is_disabled());
    item(&h, "Use Legacy").click();
    h.run_steps(4);
    let now = fields(&h, id);
    assert_eq!((now.bool(USE_LEGACY), now.bool(MORE_ACCURATE)), (Some(true), Some(false)));
    assert_eq!(menu_rows(&now), [(Setting::UseLegacy, "Use Legacy", true, true), (Setting::MoreAccurate, "More Accurate", false, true)]);

    // Now More Accurate can be picked.
    h.get_by_role_and_label(Role::Button, "Smart Sharpen settings").click();
    h.run_steps(4);
    assert!(!item(&h, "More Accurate").accesskit_node().is_disabled());
    item(&h, "More Accurate").click();
    h.run_steps(4);
    let now = fields(&h, id);
    assert_eq!((now.bool(USE_LEGACY), now.bool(MORE_ACCURATE)), (Some(true), Some(true)));
    assert_eq!(menu_rows(&now)[1], (Setting::MoreAccurate, "More Accurate", true, true));
    assert_eq!((&sent(&h, id)[USE_LEGACY], &sent(&h, id)[MORE_ACCURATE]), (&json!(true), &json!(true)));

    // Use Legacy off greys More Accurate again and takes its check.
    let mut values = now.clone();
    pick(&mut values, Setting::UseLegacy);
    assert_eq!(menu_rows(&values), [(Setting::UseLegacy, "Use Legacy", false, true), (Setting::MoreAccurate, "More Accurate", false, false)]);
    // A pick of the greyed entry does nothing.
    pick(&mut values, Setting::MoreAccurate);
    assert_eq!(values.bool(MORE_ACCURATE), Some(false));
    // The control channel sets the two as it sets the rows, and refuses what is no true or false.
    set(&mut h, id, USE_LEGACY, json!(false)).unwrap();
    assert_eq!(fields(&h, id).bool(USE_LEGACY), Some(false));
    assert!(set(&mut h, id, USE_LEGACY, json!("yes")).is_err());
    assert!(set(&mut h, id, MORE_ACCURATE, json!(true)).is_err(), "greyed until Use Legacy is on");
    set(&mut h, id, USE_LEGACY, json!(true)).unwrap();
    set(&mut h, id, MORE_ACCURATE, json!(true)).unwrap();
    set(&mut h, id, USE_LEGACY, json!(false)).unwrap();
    assert_eq!(fields(&h, id).bool(MORE_ACCURATE), Some(false));
}

/// The menu works by keyboard: the focused gear opens it with Space, the arrows walk its entries and Enter picks.
#[test]
fn the_menu_works_by_keyboard() {
    let mut h = app();
    let id = dialog(&mut h);
    h.get_by_role_and_label(Role::Button, "Smart Sharpen settings").focus();
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(4);
    assert!(
        [Role::MenuItemCheckBox, Role::MenuItem].into_iter().any(|role| h.query_by_role_and_label(role, "Use Legacy").is_some()),
        "Space on the gear opens the menu"
    );
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(fields(&h, id).bool(USE_LEGACY), Some(true), "Enter picks Use Legacy");
    // Again, one entry further down: More Accurate.
    h.get_by_role_and_label(Role::Button, "Smart Sharpen settings").focus();
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(4);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    let now = fields(&h, id);
    assert_eq!((now.bool(USE_LEGACY), now.bool(MORE_ACCURATE)), (Some(true), Some(true)), "Enter picks More Accurate");
}

/// With Use Legacy on, Reduce Noise is greyed and blank, is not sent, and has no effect on the pixels.
#[test]
fn use_legacy_greys_reduce_noise_which_then_has_no_effect() {
    let mut h = app();
    let rows = rows(&mut h);
    let id = dialog(&mut h);
    let noise = row(&rows, "reduceNoise");
    assert!(noise.enabled(&fields(&h, id)));
    assert!(sent(&h, id).get("reduceNoise").is_some());
    set(&mut h, id, USE_LEGACY, json!(true)).unwrap();
    assert!(!noise.enabled(&fields(&h, id)), "greyed under Use Legacy");
    assert!(sent(&h, id).get("reduceNoise").is_none(), "{}", sent(&h, id));
    // The other rows and the section stay available.
    for key in ["amount", "radius", "remove", "shadowFade", "highlightRadius"] {
        assert!(row(&rows, key).enabled(&fields(&h, id)), "{key}");
    }
    set(&mut h, id, USE_LEGACY, json!(false)).unwrap();
    assert!(noise.enabled(&fields(&h, id)));
    cancel(&mut h, id);

    let older = |noise: u32| run_with(&[("reduceNoise", json!(noise)), (USE_LEGACY, json!(true))]);
    assert!(older(0) == older(100), "Reduce Noise has no effect with Use Legacy");
    // The three variants give three pictures.
    let (newer, older, accurate) = (run_with(&[]), older(0), run_with(&[(USE_LEGACY, json!(true)), (MORE_ACCURATE, json!(true))]));
    assert!(newer != older && older != accurate && newer != accurate);
}

/// The two settings are remembered after OK like the dialog's other values, and a stored filter or step without them
/// is the newer variant without fades, whatever the dialog used last.
#[test]
fn the_settings_are_remembered_and_stored_filters_open_on_their_own() {
    let mut h = app();
    let id = dialog(&mut h);
    set(&mut h, id, USE_LEGACY, json!(true)).unwrap();
    set(&mut h, id, MORE_ACCURATE, json!(true)).unwrap();
    set(&mut h, id, TONES_OPEN, json!(true)).unwrap();
    set(&mut h, id, "shadowFade", json!(40)).unwrap();
    confirm(&mut h, id);
    let id = dialog(&mut h);
    let again = fields(&h, id);
    assert_eq!((again.bool(USE_LEGACY), again.bool(MORE_ACCURATE), again.number("shadowFade")), (Some(true), Some(true), Some(40.0)));
    cancel(&mut h, id);

    let stored = json!({"amount": 150, "radius": 2, "reduceNoise": 10, "remove": "lensBlur"}).as_object().unwrap().clone();
    let id = open_smart_edit(h.state_mut(), SMART_SHARPEN, &stored, Value::Null).unwrap();
    h.run_steps(3);
    let opened = fields(&h, id);
    assert_eq!((opened.bool(USE_LEGACY), opened.bool(MORE_ACCURATE), opened.number("shadowFade")), (Some(false), Some(false), Some(0.0)));
    let goes = sent(&h, id);
    assert_eq!((goes[USE_LEGACY].as_bool(), goes["shadowWidth"].as_f64(), goes["reduceNoise"].as_f64()), (Some(false), Some(50.0), Some(10.0)));
    cancel(&mut h, id);

    // One stored with the settings opens on them, with the section shown when it fades.
    let stored = json!({"amount": 150, "radius": 2, "remove": "lensBlur", "useLegacy": true, "moreAccurate": true, "highlightFade": 60, "highlightWidth": 20, "highlightRadius": 7})
        .as_object()
        .unwrap()
        .clone();
    let id = open_smart_edit(h.state_mut(), SMART_SHARPEN, &stored, Value::Null).unwrap();
    h.run_steps(3);
    let opened = fields(&h, id);
    assert_eq!((opened.bool(USE_LEGACY), opened.bool(MORE_ACCURATE)), (Some(true), Some(true)));
    assert_eq!((opened.number("highlightFade"), opened.number("highlightWidth"), opened.number("highlightRadius")), (Some(60.0), Some(20.0), Some(7.0)));
    assert_eq!((opened.number("shadowFade"), opened.bool(TONES_OPEN)), (Some(0.0), Some(true)));
    cancel(&mut h, id);

    // The editor of a recorded step: without the settings it shows the newer variant, with them its own.
    for step in [json!({"amount": 150, "radius": 2}), json!({}), Value::Null] {
        let id = crate::panels::actions::open_recorded_editor(h.state_mut(), SMART_SHARPEN, &step).unwrap();
        h.run_steps(3);
        let opened = fields(&h, id);
        assert_eq!((opened.bool(USE_LEGACY), opened.bool(MORE_ACCURATE), opened.number("shadowFade")), (Some(false), Some(false), Some(0.0)), "{step}");
        cancel(&mut h, id);
    }
    let step = json!({"amount": 200, "radius": 1, "remove": "lensBlur", "useLegacy": true, "moreAccurate": false, "shadowFade": 25});
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), SMART_SHARPEN, &step).unwrap();
    h.run_steps(3);
    let opened = fields(&h, id);
    assert_eq!((opened.bool(USE_LEGACY), opened.bool(MORE_ACCURATE), opened.number("shadowFade")), (Some(true), Some(false), Some(25.0)));
}

/// A recorded step's editor shows the step's fades and both menu settings in a dialog that was never opened before:
/// its section is closed and Use Legacy off, which would refuse the fades and More Accurate.
#[test]
fn a_recorded_step_opens_with_its_fades_and_both_settings_in_a_fresh_dialog() {
    let mut h = app();
    let step = json!({"amount": 200, "radius": 1, "remove": "lensBlur", "useLegacy": true, "moreAccurate": true, "shadowFade": 25, "highlightWidth": 80});
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), SMART_SHARPEN, &step).unwrap();
    h.run_steps(3);
    let opened = fields(&h, id);
    assert_eq!((opened.bool(USE_LEGACY), opened.bool(MORE_ACCURATE)), (Some(true), Some(true)));
    assert_eq!((opened.number("shadowFade"), opened.number("highlightWidth"), opened.bool(TONES_OPEN)), (Some(25.0), Some(80.0), Some(true)));
    let goes = sent(&h, id);
    assert_eq!((goes[USE_LEGACY].as_bool(), goes[MORE_ACCURATE].as_bool(), goes["shadowFade"].as_f64()), (Some(true), Some(true), Some(25.0)));
    cancel(&mut h, id);

    // Fades the dialog used last, left in a closed section, do not reach a step that names none.
    let mut h = app();
    let id = dialog(&mut h);
    set(&mut h, id, TONES_OPEN, json!(true)).unwrap();
    set(&mut h, id, "shadowFade", json!(40)).unwrap();
    set(&mut h, id, TONES_OPEN, json!(false)).unwrap();
    confirm(&mut h, id);
    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), SMART_SHARPEN, &json!({"amount": 200, "radius": 1})).unwrap();
    h.run_steps(3);
    let opened = fields(&h, id);
    assert_eq!((opened.number("shadowFade"), opened.bool(TONES_OPEN)), (Some(0.0), Some(false)), "a step without fades leaves the section closed");
    assert_eq!(sent(&h, id)["shadowFade"].as_f64(), Some(0.0));
}
