//! #14013: sources without exposure data open Manually Set EV after the source dialog: brightest first, < / > greyed at
//! the ends, "Image N of M", radio 1 with 1/60, 4.0 and 100 (and the measured entry lists), radio 2 an EV greyed at 0,
//! values carried to images not set yet, OK greyed until every image was shown, Cancel with no document; the values
//! reach the merge as `exposures` (higher is brighter), and sources with EXIF exposure data skip the dialog.

use std::sync::Arc;

use craft::host::ScriptedFiles;
use craft::ui::dialog::StackDialog;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;
use crate::dialogs::hdr_sources_dialog;

/// A fresh folder for `tag` with an 8×6 PNG per `(name, grey)`; with `exif`, each file carries the exposure time
/// given (f/4, ISO 100). Returns the paths.
fn pngs(tag: &str, files: &[(&str, u8, Option<f64>)]) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("photocraft-hdr-ev-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    files
        .iter()
        .map(|(name, grey, time)| {
            let colour = [f64::from(*grey) / 255.0; 3];
            let mut doc = {
                let mut s = photocraft_engine::Session::new();
                s.execute("file.new", json!({"width": 8, "height": 6, "background": "backgroundColor", "backgroundColor": colour})).unwrap();
                (*s.active().unwrap().doc).clone()
            };
            if let Some(t) = time {
                let info = photocraft_algo::exif::CameraInfo { exposure_time: Some(*t), f_number: Some(4.0), iso: Some(100.0), ..Default::default() };
                doc.metadata.exif = Some(photocraft_algo::exif::build(&info).into());
            }
            let p = dir.join(name).to_string_lossy().into_owned();
            let ext = if time.is_some() { "jpg" } else { "png" };
            let p = p.replace(".png", &format!(".{ext}"));
            let bytes = photocraft_io::export(&doc, &p, &Default::default()).unwrap().bytes;
            std::fs::write(&p, bytes).unwrap();
            p
        })
        .collect()
}

fn new_app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(Arc::new(ScriptedFiles::answering([]))), ..Default::default() })
}

/// The source dialog from the menu, filled with `paths` and confirmed; the dialog that opened after it.
fn through_sources(app: &mut PhotocraftApp, paths: &[String]) -> Option<(DialogId, String)> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, hdr_sources_dialog::COMMAND, Value::Null).unwrap();
    let id = app.framework.dialogs.get::<HostedParamDialog>().unwrap().id();
    crate::dialogs::testing::show(app);
    app.framework.dialogs.set_json_field(&ctx, id, hdr_sources_dialog::FILES, json!(paths)).unwrap();
    crate::dialogs::testing::show(app);
    crate::dialogs::testing::confirm(app, id).unwrap();
    let next = app.framework.dialogs.get::<HostedParamDialog>()?;
    let out = (next.id(), StackDialog::key(next).unwrap_or_default().to_owned());
    crate::dialogs::testing::show(app);
    Some(out)
}

fn values(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone()
}

/// Steps to position `to` the way **<** / **>** do.
fn step(app: &mut PhotocraftApp, id: DialogId, to: usize, count: usize) {
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap();
    let mut fields = dialog.fields().clone();
    go(&mut fields, to, count);
    for (key, value) in fields.iter() {
        dialog.set_field(key, value.clone());
    }
    crate::dialogs::testing::show(app);
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    crate::dialogs::testing::show(app);
}

#[test]
fn sources_without_exposure_data_open_manually_set_ev_brightest_first() {
    let paths = pngs("order", &[("minus2.png", 40, None), ("zero.png", 110, None), ("plus2.png", 220, None)]);
    let mut app = new_app();
    let (id, key) = through_sources(&mut app, &paths).expect("a dialog after the sources");
    assert_eq!(key, KEY, "Manually Set EV, not the settings form");
    let captured = params::captured(&app, KEY);
    assert_eq!(captured["order"], json!([2, 1, 0]), "the +2 file first, then 0, then -2");
    let fields = values(&app, id);
    assert_eq!(fields.int(AT), Some(0));
    assert_eq!(fields.text(BY), Some(CAMERA), "radio 1 by default");
    assert_eq!(fields.text(TIME), Some(DEFAULT_TIME));
    assert_eq!(fields.text(F_STOP), Some(DEFAULT_F_STOP));
    assert_eq!(fields.text(ISO), Some(DEFAULT_ISO));
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err(), "OK waits until every image was shown");
}

#[test]
fn the_entry_lists_and_defaults_are_the_measured_ones() {
    assert_eq!(TIMES.len(), 16);
    assert_eq!((TIMES[0], TIMES[5], TIMES[15]), ("1/2000", "1/60", "16"));
    assert_eq!(F_STOPS, ["1.0", "1.4", "2.0", "2.8", "4.0", "5.6", "8.0", "11.0", "16.0", "22.0", "32.0"]);
    assert_eq!(ISOS, ["25", "50", "100", "200", "400", "800", "1600"]);
    assert_eq!((DEFAULT_TIME, DEFAULT_F_STOP, DEFAULT_ISO), ("1/60", "4.0", "100"));
    assert_eq!(seconds("1/60"), Some(1.0 / 60.0));
    assert_eq!(seconds("2"), Some(2.0));
    assert_eq!(seconds("x"), None);
    assert_eq!(seconds("1/0"), None);
}

#[test]
fn a_value_carries_to_an_image_not_set_yet_and_ok_waits_for_every_image() {
    let paths = pngs("carry", &[("a.png", 40, None), ("b.png", 110, None), ("c.png", 220, None)]);
    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    set(&mut app, id, BY, json!(EV_MODE));
    set(&mut app, id, EV, json!(2.0));
    step(&mut app, id, 1, 3);
    assert_eq!(values(&app, id).number(EV), Some(2.0), "image 2 shows EV 2 after image 1 was set to 2");
    assert!(crate::dialogs::testing::confirm(&mut app, id).is_err(), "image 3 not shown yet");
    set(&mut app, id, EV, json!(0.0));
    step(&mut app, id, 2, 3);
    set(&mut app, id, EV, json!(-2.0));
    step(&mut app, id, 0, 3);
    assert_eq!(values(&app, id).number(EV), Some(2.0), "an image set before shows its own value");
    let fields = values(&app, id);
    assert!(all_seen(&fields, 3));
    assert_eq!(evs_by_position(&fields, 3), Some(vec![2.0, 0.0, -2.0]));
}

#[test]
fn ok_merges_with_the_evs_in_list_order_and_cancel_leaves_no_document() {
    let paths = pngs("ok", &[("minus2.png", 40, None), ("zero.png", 110, None), ("plus2.png", 220, None)]);
    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    set(&mut app, id, BY, json!(EV_MODE));
    for (position, ev) in [2.0, 0.0, -2.0].into_iter().enumerate() {
        step(&mut app, id, position, 3);
        set(&mut app, id, EV, json!(ev));
    }
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let form = app.framework.dialogs.get::<HostedParamDialog>().expect("the settings form");
    assert_eq!(StackDialog::key(form), Some(hdr_sources_dialog::COMMAND));
    let form_id = form.id();
    crate::dialogs::testing::show(&mut app);
    assert_eq!(values(&app, form_id).get("exposures"), Some(&FieldValue::Json(json!([-2.0, 0.0, 2.0]))), "list order, higher is brighter");
    crate::dialogs::testing::confirm(&mut app, form_id).unwrap();
    assert_eq!(app.session.documents().len(), 1, "one merged document");

    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert!(app.framework.dialogs.get::<HostedParamDialog>().is_none(), "Cancel ends the run");
    assert!(app.session.documents().is_empty(), "no document");
}

#[test]
fn identical_values_are_accepted_and_radio_one_converts_like_exif() {
    let paths = pngs("same", &[("a.png", 60, None), ("b.png", 200, None)]);
    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    step(&mut app, id, 1, 2);
    let fields = values(&app, id);
    let ev = ev_of(1.0 / 60.0, 4.0, 100.0).unwrap();
    assert_eq!(evs_by_position(&fields, 2), Some(vec![ev, ev]));
    let factor = photocraft_algo::exif::CameraInfo { exposure_time: Some(1.0 / 60.0), f_number: Some(4.0), iso: Some(100.0), ..Default::default() }
        .exposure_factor()
        .unwrap();
    assert!((2f64.powf(ev) - factor).abs() < 1e-12, "the EV is the EXIF exposure factor's log2");
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let form_id = app.framework.dialogs.get::<HostedParamDialog>().unwrap().id();
    crate::dialogs::testing::show(&mut app);
    crate::dialogs::testing::confirm(&mut app, form_id).unwrap();
    assert_eq!(app.session.documents().len(), 1, "identical values merge");
}

#[test]
fn each_run_starts_again_at_radio_one_with_the_defaults() {
    let paths = pngs("fresh", &[("a.png", 60, None), ("b.png", 200, None)]);
    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    set(&mut app, id, BY, json!(EV_MODE));
    set(&mut app, id, EV, json!(3.0));
    step(&mut app, id, 1, 2);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let form_id = app.framework.dialogs.get::<HostedParamDialog>().unwrap().id();
    crate::dialogs::testing::cancel(&mut app, form_id).unwrap();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    let fields = values(&app, id);
    assert_eq!((fields.text(BY), fields.text(TIME), fields.text(F_STOP), fields.text(ISO)), (Some(CAMERA), Some("1/60"), Some("4.0"), Some("100")));
}

#[test]
fn sources_with_exif_exposure_data_skip_the_dialog() {
    let paths = pngs("exif", &[("a.png", 60, Some(1.0 / 250.0)), ("b.png", 200, Some(1.0 / 15.0))]);
    let mut app = new_app();
    let (_, key) = through_sources(&mut app, &paths).unwrap();
    assert_eq!(key, hdr_sources_dialog::COMMAND, "straight to the settings form");
}

#[test]
fn the_exposures_param_still_works_without_the_dialog() {
    let paths = pngs("param", &[("a.png", 60, None), ("b.png", 200, None)]);
    let mut s = photocraft_engine::Session::new();
    let out = s.execute(hdr_sources_dialog::COMMAND, json!({"paths": paths, "exposures": [-1.0, 1.0], "mode": "16"})).unwrap();
    assert_eq!(out["exposureSource"], "params");
}

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let files: Arc<dyn craft::host::Files> = Arc::new(ScriptedFiles::answering(vec![]));
    Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() })
    })
}

fn disabled(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn the_arrows_grey_at_the_ends_and_ev_greys_until_its_radio() {
    let paths = pngs("ui", &[("a.png", 40, None), ("b.png", 110, None), ("c.png", 220, None)]);
    let sources = photocraft_engine::photo_cmds::hdr_sources::hdr_sources(&photocraft_engine::Session::new(), &paths, 64).unwrap();
    let mut h = harness();
    open(h.state_mut(), &paths, true, &sources);
    h.run_steps(3);
    let _ = h.get_by_label("Image 1 of 3");
    let _ = h.get_by_label("c.png");
    assert!(disabled(&h, "<") && !disabled(&h, ">"), "image 1");
    assert!(h.query_all_by_label_contains("EV").any(|n| n.accesskit_node().is_disabled()), "the EV field is greyed");
    assert!(disabled(&h, "OK"));
    assert!(h.query_all_by_label_contains("Exposure Time").any(|n| !n.accesskit_node().is_disabled()));
    h.get_by_label(">").click();
    h.run_steps(3);
    let _ = h.get_by_label("Image 2 of 3");
    h.get_by_label(">").click();
    h.run_steps(3);
    let _ = h.get_by_label("Image 3 of 3");
    assert!(!disabled(&h, "<") && disabled(&h, ">"), "last image");
    assert!(!disabled(&h, "OK"), "every image shown");
}

/// #22447: the image (preview, < and >, "Image N of M", the name) stands on the left and the radios with their fields
/// on the right, beside it rather than under it.
#[test]
fn the_image_stands_left_of_the_radios_and_their_fields() {
    let paths = pngs("layout", &[("a.png", 40, None), ("b.png", 110, None), ("c.png", 220, None)]);
    let sources = photocraft_engine::photo_cmds::hdr_sources::hdr_sources(&photocraft_engine::Session::new(), &paths, 64).unwrap();
    let mut h = harness();
    open(h.state_mut(), &paths, true, &sources);
    h.run_steps(3);
    let rect = |label: &str| h.get_by_label(label).rect();
    let image = [rect("<"), rect(">"), rect("Image 1 of 3"), rect("c.png")];
    let image_right = image.iter().map(|r| r.max.x).fold(f32::MIN, f32::max);
    let image_bottom = image.iter().map(|r| r.max.y).fold(f32::MIN, f32::max);
    let radio = rect("Exposure Time, f-Stop and ISO");
    let ev_radio = h.query_all_by_label("EV").map(|n| n.rect()).min_by(|a, b| a.min.y.total_cmp(&b.min.y)).expect("the EV radio");
    // The three combo boxes: every control named after one of their captions, other than the radio.
    const RADIO_ONE: &str = "Exposure Time, f-Stop and ISO";
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l != RADIO_ONE);
    let fields: Vec<_> = ["Exposure Time", "f-Stop", "ISO"]
        .into_iter()
        .flat_map(|caption| h.query_all_by_label_contains(caption).filter(named).map(|n| n.rect()).collect::<Vec<_>>())
        .collect();
    assert!(fields.len() >= 3, "the three combo boxes: {fields:?}");
    for r in fields.iter().chain([&radio, &ev_radio]) {
        assert!(r.min.x > image_right, "a value control starts right of the image: {r:?} vs {image_right}");
    }
    assert!(radio.min.y < image_bottom, "radio 1 stands beside the image, not under it: {radio:?} vs {image_bottom}");
    // Each radio's fields stand under it: the combo boxes between radio 1 and radio 2.
    for r in &fields {
        assert!(r.min.y > radio.min.y && r.min.y < ev_radio.min.y, "{r:?} between {radio:?} and {ev_radio:?}");
    }
}

/// CodeRabbit's question on #22419: the `exposures` a manual-EV run handed to the settings form must not reach a later
/// merge whose sources all carry EXIF exposure data.
#[test]
fn manual_exposures_do_not_carry_into_a_later_exif_merge() {
    let plain = pngs("carry-plain", &[("a.png", 60, None), ("b.png", 200, None)]);
    let exif = pngs("carry-exif", &[("c.png", 60, Some(1.0 / 250.0)), ("d.png", 200, Some(1.0 / 15.0))]);
    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &plain).unwrap();
    set(&mut app, id, BY, json!(EV_MODE));
    set(&mut app, id, EV, json!(3.0));
    step(&mut app, id, 1, 2);
    set(&mut app, id, EV, json!(-3.0));
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let form_id = app.framework.dialogs.get::<HostedParamDialog>().unwrap().id();
    crate::dialogs::testing::show(&mut app);
    assert!(values(&app, form_id).get("exposures").is_some());
    crate::dialogs::testing::confirm(&mut app, form_id).unwrap();
    assert_eq!(app.session.documents().len(), 1, "the manual-EV merge ran");

    let (form_id, key) = through_sources(&mut app, &exif).unwrap();
    assert_eq!(key, hdr_sources_dialog::COMMAND);
    assert_eq!(values(&app, form_id).get("exposures"), None, "no exposures from the earlier run");
    let params = crate::filter_dialog::command_params(hdr_sources_dialog::COMMAND, &values(&app, form_id));
    assert!(params.get("exposures").is_none(), "{params}");
    crate::dialogs::testing::confirm(&mut app, form_id).unwrap();
    assert_eq!(app.session.documents().len(), 2, "the EXIF merge ran");
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

/// The merge raises 2 to each EV, so an EV whose factor is infinite (1024) or zero (-1075) keeps OK greyed instead of
/// failing the merge after this dialog closed.
#[test]
fn an_ev_whose_exposure_factor_overflows_is_no_value() {
    let mut fields = DialogFields::new();
    fields.set(BY, FieldValue::Text(EV_MODE.into()));
    for (ev, valid) in [(2.0, true), (-20.0, true), (1023.0, true), (1024.0, false), (-1075.0, false)] {
        fields.set(EV, FieldValue::Number(ev));
        assert_eq!(current_ev(&fields).is_some(), valid, "EV {ev}");
    }
    let mut both = fields.clone();
    both.set(AT, FieldValue::Int(0));
    both.set(SET, FieldValue::Json(json!([{BY: EV_MODE, EV: 1.0}, Value::Null])));
    both.set(EV, FieldValue::Number(1024.0));
    go(&mut both, 1, 2);
    assert_eq!(evs_by_position(&both, 2), None, "OK stays greyed with EV 1024 set");
}

/// A stored position past the images (automation's `image` write) no longer grows the per-image values to that size.
#[test]
fn a_stored_position_past_the_images_does_not_grow_the_kept_values() {
    let mut fields = DialogFields::new();
    fields.set(AT, FieldValue::Int(100_000));
    fields.set(SEEN, FieldValue::Json(json!([true, true])));
    fields.set(SET, FieldValue::Json(json!([Value::Null, Value::Null])));
    assert_eq!(evs_by_position(&fields, 2), None, "nothing was set for either image");
    go(&mut fields, 0, 2);
    assert_eq!(json_list(&fields, SET).len(), 2, "the kept values stay one per image");
    assert_eq!(at(&fields), 0);
}

/// Automation's `image` write steps like **<** / **>**: the image left keeps its values, the new one is marked seen and
/// shows its own values; a position past the images is refused.
#[test]
fn an_image_write_from_automation_steps_like_the_arrows() {
    let paths = pngs("auto-step", &[("a.png", 40, None), ("b.png", 110, None), ("c.png", 220, None)]);
    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    set(&mut app, id, BY, json!(EV_MODE));
    set(&mut app, id, EV, json!(2.0));
    set(&mut app, id, AT, json!(1));
    let fields = values(&app, id);
    assert_eq!(at(&fields), 1);
    assert_eq!(json_list(&fields, SEEN), vec![json!(true), json!(true), json!(false)], "image 2 is marked seen");
    assert_eq!(json_list(&fields, SET).first().and_then(|v| v.get(EV)).and_then(Value::as_f64), Some(2.0), "image 1 kept its EV");
    set(&mut app, id, EV, json!(0.0));
    set(&mut app, id, AT, json!(2));
    set(&mut app, id, EV, json!(-2.0));
    set(&mut app, id, AT, json!(0));
    assert_eq!(values(&app, id).number(EV), Some(2.0), "image 1 shows its own value again");
    assert_eq!(evs_by_position(&values(&app, id), 3), Some(vec![2.0, 0.0, -2.0]));

    let ctx = app.ctx().clone();
    for bad in [json!(3), json!(1_000_000_000), json!(-1), json!("1"), json!(1.5)] {
        assert!(app.framework.dialogs.set_json_field(&ctx, id, AT, bad.clone()).is_err(), "{bad} is refused");
    }
    let fields = values(&app, id);
    assert_eq!(at(&fields), 0, "a refused write leaves the image shown");
    assert_eq!(json_list(&fields, SET).len(), 3);
    assert!(app.framework.dialogs.set_json_field(&ctx, id, SEEN, json!([true, true, true, true, true])).is_err(), "the seen list keeps one entry per image");
}

/// Automation's `set` write is what OK merges and what a step keeps: the shown image's entry is loaded into the fields,
/// so the fields' older values do not overwrite it.
#[test]
fn a_set_write_from_automation_is_what_ok_and_a_step_keep() {
    let paths = pngs("auto-set", &[("a.png", 40, None), ("b.png", 110, None), ("c.png", 220, None)]);
    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    let list = json!([{BY: EV_MODE, EV: 2.0}, {BY: EV_MODE, EV: 0.0}, {BY: EV_MODE, EV: -2.0}]);
    set(&mut app, id, SET, list.clone());
    let fields = values(&app, id);
    assert_eq!((fields.text(BY), fields.number(EV)), (Some(EV_MODE), Some(2.0)), "the shown image's entry is in the fields");
    assert_eq!(evs_by_position(&fields, 3), Some(vec![2.0, 0.0, -2.0]), "OK merges the values set");
    step(&mut app, id, 1, 3);
    step(&mut app, id, 2, 3);
    let fields = values(&app, id);
    let first = json_list(&fields, SET).first().cloned().unwrap_or_default();
    assert_eq!((first.get(BY), first.get(EV)), (Some(&json!(EV_MODE)), Some(&json!(2.0))), "stepping away keeps image 1's entry as set");
    assert_eq!(evs_by_position(&fields, 3), Some(vec![2.0, 0.0, -2.0]));

    let mut app = new_app();
    let (id, _) = through_sources(&mut app, &paths).unwrap();
    set(&mut app, id, TIME, json!("1/30"));
    set(&mut app, id, SET, json!([Value::Null, {BY: EV_MODE, EV: 3.0}, Value::Null]));
    assert_eq!(values(&app, id).text(TIME), Some("1/30"), "a null entry for the shown image leaves the fields");
}

/// A `set` entry that leaves out some values means their defaults, for the image shown as for the others (OK reads an
/// entry on its own): it does not take over what the fields held before.
#[test]
fn a_set_entry_without_some_values_shows_their_defaults() {
    let mut fields = DialogFields::new();
    fields.set(AT, FieldValue::Int(0));
    fields.set(SEEN, FieldValue::Json(json!([true, true])));
    fields.set(SET, FieldValue::Json(json!([Value::Null, Value::Null])));
    fields.set(F_STOP, FieldValue::Text("8.0".into()));
    fields.set(ISO, FieldValue::Text("400".into()));
    let entry = json!({BY: CAMERA, TIME: "1/30"});
    set_image(&mut fields, SET, json!([entry, entry])).unwrap();
    assert_eq!((fields.text(TIME), fields.text(F_STOP), fields.text(ISO)), (Some("1/30"), Some(DEFAULT_F_STOP), Some(DEFAULT_ISO)));
    let evs = evs_by_position(&fields, 2).unwrap();
    assert_eq!(evs.first(), evs.get(1), "the shown image and the other read the same entry the same way");
}

/// CodeRabbit on #22989: stepping to an image whose stored entry leaves out some values shows their defaults, as OK
/// reads that entry, not what the image left showed.
#[test]
fn stepping_to_an_entry_without_some_values_shows_their_defaults() {
    let mut fields = DialogFields::new();
    fields.set(AT, FieldValue::Int(0));
    fields.set(SEEN, FieldValue::Json(json!([true, false])));
    fields.set(SET, FieldValue::Json(json!([Value::Null, Value::Null])));
    let list = json!([{BY: CAMERA, TIME: "1/60", F_STOP: "8.0", ISO: "100"}, {BY: CAMERA, TIME: "1/60"}]);
    set_image(&mut fields, SET, list).unwrap();
    assert_eq!(fields.text(F_STOP), Some("8.0"), "image 1's entry is shown");
    let before = evs_by_position(&fields, 2).unwrap();
    go(&mut fields, 1, 2);
    assert_eq!((fields.text(TIME), fields.text(F_STOP), fields.text(ISO)), (Some("1/60"), Some(DEFAULT_F_STOP), Some(DEFAULT_ISO)));
    assert_eq!(evs_by_position(&fields, 2), Some(before), "the step does not change what OK merges");
}

/// An EV-mode entry without its EV is EV 0 for OK as for the fields that show it, before and after stepping to it.
#[test]
fn an_ev_entry_without_its_ev_reads_as_zero_wherever_it_is_read() {
    let mut fields = DialogFields::new();
    fields.set(AT, FieldValue::Int(0));
    fields.set(SEEN, FieldValue::Json(json!([true, false])));
    fields.set(SET, FieldValue::Json(json!([Value::Null, Value::Null])));
    set_image(&mut fields, SET, json!([{BY: EV_MODE, EV: 2.0}, {BY: EV_MODE}])).unwrap();
    assert_eq!(evs_by_position(&fields, 2), Some(vec![2.0, 0.0]), "before the step");
    go(&mut fields, 1, 2);
    assert_eq!(fields.number(EV), Some(0.0));
    assert_eq!(evs_by_position(&fields, 2), Some(vec![2.0, 0.0]), "after the step");
}

/// A `set` write whose entry holds a wrong-typed value or an unknown `by` is refused, naming the position and the key,
/// and changes nothing: read as the defaults, it would merge EV 0 with no error (#22989 review).
#[test]
fn a_set_entry_with_a_wrong_typed_value_is_refused() {
    let mut fields = DialogFields::new();
    fields.set(AT, FieldValue::Int(0));
    fields.set(SEEN, FieldValue::Json(json!([true, true])));
    fields.set(SET, FieldValue::Json(json!([Value::Null, Value::Null])));
    for (bad, names) in [
        (json!([Value::Null, {BY: EV_MODE, EV: "2"}]), "set[1].ev"),
        (json!([{BY: "EV"}, Value::Null]), "set[0].by"),
        (json!([{BY: CAMERA, TIME: 60}, Value::Null]), "set[0].exposureTime"),
        (json!([Value::Null, {F_STOP: 4.0}]), "set[1].fStop"),
        (json!([Value::Null, {ISO: true}]), "set[1].iso"),
        (json!([3, Value::Null]), "set[0]"),
    ] {
        let err = set_image(&mut fields, SET, bad.clone()).expect_err(&format!("{bad} is refused"));
        assert!(err.contains(names), "{bad}: {err}");
        assert_eq!(json_list(&fields, SET), vec![Value::Null, Value::Null], "{bad} changes nothing");
    }
    set_image(&mut fields, SET, json!([{BY: EV_MODE, EV: 2}, {BY: CAMERA, TIME: "1/30", F_STOP: "8.0", ISO: "400"}])).unwrap();
}
