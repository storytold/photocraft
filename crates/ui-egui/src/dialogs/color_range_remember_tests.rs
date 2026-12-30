//! Session memory for Color Range: the last confirmed settings and sampled colours come back on
//! the next opening, as Lab D50 colours, in any document of the same app. Session only; Cancel
//! keeps the memory, and a failed apply stores nothing.

use super::*;
use craft::keymap::Mods;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Color, ColorMode, SampleType, Size};
use photocraft_geom::Rect as GRect;

/// 40 × 30: red block (0..20, 0..15), blue block (20..40, 0..15), black and white below.
fn session_with_doc() -> photocraft_engine::Session {
    let mut doc = Document::with_background("cr", Size::new(40, 30), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let bg = doc.layers[0].surface_mut().unwrap();
    bg.fill_rect(GRect::new(0, 0, 20, 15), &[1.0, 0.0, 0.0, 1.0]);
    bg.fill_rect(GRect::new(20, 0, 40, 15), &[0.0, 0.0, 1.0, 1.0]);
    bg.fill_rect(GRect::new(0, 15, 20, 30), &[0.0, 0.0, 0.0, 1.0]);
    let mut s = photocraft_engine::Session::new();
    s.add_document(doc, None);
    s
}

fn swapped_doc() -> Document {
    let mut doc = Document::with_background("swapped", Size::new(40, 30), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let bg = doc.layers[0].surface_mut().unwrap();
    bg.fill_rect(GRect::new(0, 0, 20, 15), &[0.0, 0.0, 1.0, 1.0]);
    bg.fill_rect(GRect::new(20, 0, 40, 15), &[1.0, 0.0, 0.0, 1.0]);
    bg.fill_rect(GRect::new(0, 15, 20, 30), &[0.0, 0.0, 0.0, 1.0]);
    doc
}

fn app_with_doc() -> Box<PhotocraftApp> {
    PhotocraftApp::new(session_with_doc(), crate::Services::default())
}

fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 900.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app| {
            crate::menus::menu_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(2);
    h
}

fn hosted(app: &PhotocraftApp) -> &HostedColorRange {
    app.framework.dialogs.get::<HostedColorRange>().expect("Color Range dialog open")
}

fn hosted_mut(app: &mut PhotocraftApp) -> &mut HostedColorRange {
    app.framework.dialogs.get_mut::<HostedColorRange>().expect("Color Range dialog open")
}

fn sample(app: &mut PhotocraftApp, at: [f64; 2], mods: Mods) {
    assert!(hosted_mut(app).sample_canvas(at, mods), "sample at {at:?}");
}

fn set_field(app: &mut PhotocraftApp, key: &str, v: Value) {
    let id = app.framework.dialogs.stack().top().expect("Color Range dialog open");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, v).unwrap_or_else(|e| panic!("the dialog takes `{key}`: {e}"));
}

fn set(h: &mut Harness<'static, Box<PhotocraftApp>>, key: &str, v: Value) {
    set_field(h.state_mut(), key, v);
    h.run_steps(3);
}

fn ok(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let id = h.state().framework.dialogs.stack().top().expect("Color Range dialog open");
    let _ = crate::dialogs::testing::confirm(h.state_mut(), id);
    h.run_steps(3);
}

fn cancel(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let id = h.state().framework.dialogs.stack().top().expect("Color Range dialog open");
    let ctx = h.state().ctx().clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(3);
}

/// Store the current dialog value as confirmed, as `take` does on a successful OK.
fn confirm(app: &PhotocraftApp, value: &ColorRangeValue) {
    let opening = opening_of(app);
    let remembered = capture(app, value, opening.as_ref());
    store_remembered(app, Some(remembered));
}

fn open_params(app: &PhotocraftApp) -> Value {
    params_with_opening(hosted(app).value(), opening_of(app).as_ref())
}

fn switch_to(app: &mut PhotocraftApp, index: usize) {
    app.run("document.activate", json!({"document": index})).unwrap();
}

#[test]
fn reopening_shows_the_last_confirmed_settings() {
    let mut h = harness(app_with_doc());
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    set(&mut h, "fuzziness", json!(12.0));
    set(&mut h, "select", json!("yellows"));
    set(&mut h, "invert", json!(true));
    set(&mut h, "select", json!("highlights"));
    set(&mut h, "highlightsLevel", json!(180.0));
    set(&mut h, "select", json!("midtones"));
    set(&mut h, "midtonesLow", json!(110.0));
    set(&mut h, "midtonesHigh", json!(140.0));
    set(&mut h, "select", json!("shadows"));
    set(&mut h, "shadowsLevel", json!(70.0));
    set(&mut h, "select", json!("yellows"));
    ok(&mut h);
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    let v = hosted(h.state()).value().clone();
    assert_eq!(v.select, ColorRangeSelect::Yellows);
    assert!(v.invert);
    assert_eq!(v.fuzziness, 12.0);
    assert_eq!(v.highlights_level, 180.0);
    assert_eq!((v.midtones_low, v.midtones_high), (110.0, 140.0));
    assert_eq!(v.shadows_level, 70.0);
    assert!(!v.localized && v.range == 100.0, "Localized Color Clusters resets");
}

#[test]
fn remembered_colour_selects_by_colour_in_another_document() {
    let mut app = app_with_doc();
    open(&mut app).unwrap();
    sample(&mut app, [5.0, 5.0], Mods::default());
    set_field(&mut app, "fuzziness", json!(0.0));
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    app.session.add_document(swapped_doc(), None);
    switch_to(&mut app, 1);
    open(&mut app).unwrap();
    let v = hosted(&app).value().clone();
    assert!(v.samples.add.is_empty(), "no positions are remembered");
    assert_eq!(v.samples.recorded_color_count(), 1);
    let doc = app.session.active().unwrap().doc.clone();
    let mask = proxy_mask(&app, &doc, 1, &open_params(&app)).unwrap();
    assert_eq!((mask[5 * 40 + 25], mask[5 * 40 + 5]), (1.0, 0.0), "the remembered red, not the pixel at the old position");
}

#[test]
fn add_and_subtract_order_survives_reopening() {
    let mut app = app_with_doc();
    open(&mut app).unwrap();
    let shift = Mods { shift: true, ..Mods::default() };
    let alt = Mods { alt: true, ..Mods::default() };
    sample(&mut app, [5.0, 5.0], Mods::default());
    sample(&mut app, [25.0, 5.0], shift);
    sample(&mut app, [5.0, 20.0], alt);
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    app.session.add_document(swapped_doc(), None);
    switch_to(&mut app, 1);
    open(&mut app).unwrap();
    let p = open_params(&app);
    let added = p["addedLab"].as_array().expect("added Lab colours");
    let subtracted = p["subtractedLab"].as_array().expect("subtracted Lab colours");
    assert_eq!(added.len(), 2);
    assert_eq!(subtracted.len(), 1);
    assert!(added[0].as_array().unwrap()[2].as_f64().unwrap() > 0.0, "first added is the red");
    assert!(added[1].as_array().unwrap()[2].as_f64().unwrap() < 0.0, "second added is the blue");
    assert!(subtracted[0].as_array().unwrap()[0].as_f64().unwrap() < 10.0, "subtracted is the black");
    assert_eq!(p["order"], json!(["+", "+", "-"]));
    assert!(p.get("points").is_none() && p.get("subtractPoints").is_none());
}

#[test]
fn independent_apps_on_one_thread_do_not_share_memory() {
    let mut h = harness(app_with_doc());
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    set(&mut h, "select", json!("yellows"));
    ok(&mut h);
    let mut other = app_with_doc();
    open(&mut other).unwrap();
    let v = hosted(&other).value().clone();
    assert_eq!(v.select, ColorRangeSelect::Sampled, "a second app starts at the defaults");
    assert_eq!(v.fuzziness, 40.0);
    assert_eq!(remembered_of(h.state()).map(|r| r.value.select), Some(ColorRangeSelect::Yellows));
}

#[test]
fn remembered_colour_keeps_its_identity_across_profiles() {
    // Source: linear-sRGB tagged, half-bright red. Destination: untagged (sRGB) with the same
    // numeric pixel and with the sRGB encoding of that linear colour side by side.
    let mut source = Document::with_background("linear", Size::new(40, 30), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    source.icc_profile = Some(craft::cms::Builtin::LinearSrgb.profile().to_bytes());
    source.layers[0].surface_mut().unwrap().fill_rect(GRect::new(0, 0, 20, 15), &[0.5, 0.0, 0.0, 1.0]);
    let mut s = photocraft_engine::Session::new();
    s.add_document(source, None);
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    open(&mut app).unwrap();
    sample(&mut app, [5.0, 5.0], Mods::default());
    set_field(&mut app, "fuzziness", json!(0.0));
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    let mut encoded = [0.0f32; 3];
    let _ = craft::cms::cached(craft::cms::Builtin::LinearSrgb.profile(), craft::cms::Builtin::Srgb.profile(), craft::cms::TransformOptions::default()).unwrap().eval(&[0.5, 0.0, 0.0], &mut encoded);
    let mut dest = Document::with_background("dest", Size::new(40, 30), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let bg = dest.layers[0].surface_mut().unwrap();
    bg.fill_rect(GRect::new(0, 0, 20, 15), &[0.5, 0.0, 0.0, 1.0]);
    bg.fill_rect(GRect::new(20, 0, 40, 15), &[encoded[0], encoded[1], encoded[2], 1.0]);
    app.session.add_document(dest, None);
    switch_to(&mut app, 1);
    open(&mut app).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let mask = proxy_mask(&app, &doc, 1, &open_params(&app)).unwrap();
    assert_eq!((mask[5 * 40 + 25], mask[5 * 40 + 5]), (1.0, 0.0), "the linear red, as encoded in sRGB, not the same numbers read as sRGB");
}

#[test]
fn cancel_keeps_the_remembered_settings() {
    let mut h = harness(app_with_doc());
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    set(&mut h, "select", json!("yellows"));
    ok(&mut h);
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    set(&mut h, "select", json!("blues"));
    cancel(&mut h);
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    assert_eq!(hosted(h.state()).value().select, ColorRangeSelect::Yellows, "Cancel does not change the memory");
}

#[test]
fn unavailable_entry_falls_back_to_sampled_colours() {
    let mut app = app_with_doc();
    open(&mut app).unwrap();
    set_field(&mut app, "select", json!("yellows"));
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    let doc = Document::with_background("gray", Size::new(40, 30), ColorMode::Grayscale, SampleType::U8, Color::WHITE);
    app.session.add_document(doc, None);
    switch_to(&mut app, 1);
    open(&mut app).unwrap();
    assert_eq!(hosted(&app).value().select, ColorRangeSelect::Sampled);
}

#[test]
fn no_sample_ok_keeps_the_foreground_fallback() {
    let mut app = app_with_doc();
    open(&mut app).unwrap();
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    open(&mut app).unwrap();
    let v = hosted(&app).value().clone();
    assert_eq!(v.samples.recorded_color_count(), 0);
    assert!(open_params(&app).get("addedLab").is_none());
}

#[test]
fn direct_command_and_failed_apply_do_not_touch_memory() {
    let mut app = app_with_doc();
    open(&mut app).unwrap();
    set_field(&mut app, "select", json!("yellows"));
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    // A bad remembered-colour command fails and stores nothing.
    assert!(app.session.execute(COMMAND, json!({"select": "sampledColors", "addedLab": [[0.0, 0.0]], "fuzziness": 0})).is_err());
    // A direct command selects by its own points only.
    app.session.execute(COMMAND, json!({"select": "sampledColors", "points": [[25, 5]], "fuzziness": 0})).unwrap();
    let sel = app.session.active().unwrap().doc.selection.as_ref().expect("selection");
    assert_eq!((sel.sample_channel(25, 5, 0), sel.sample_channel(5, 5, 0)), (1.0, 0.0));
    assert_eq!(remembered_of(&app).map(|r| r.value.select), Some(ColorRangeSelect::Yellows));
}

#[test]
fn a_new_app_after_dropping_a_confirmed_app_starts_fresh() {
    {
        let mut app = app_with_doc();
        open(&mut app).unwrap();
        set_field(&mut app, "select", json!("yellows"));
        let value = hosted(&app).value().clone();
        confirm(&app, &value);
        assert_eq!(remembered_of(&app).map(|r| r.value.select), Some(ColorRangeSelect::Yellows));
    }
    let mut app = app_with_doc();
    open(&mut app).unwrap();
    let v = hosted(&app).value().clone();
    assert_eq!((v.select, v.fuzziness, v.samples.recorded_color_count()), (ColorRangeSelect::Sampled, 40.0, 0));
}

#[test]
fn two_simultaneous_apps_keep_separate_memory() {
    let mut first = app_with_doc();
    open(&mut first).unwrap();
    set_field(&mut first, "select", json!("yellows"));
    let value = hosted(&first).value().clone();
    confirm(&first, &value);
    let mut second = app_with_doc();
    open(&mut second).unwrap();
    set_field(&mut second, "select", json!("blues"));
    let value = hosted(&second).value().clone();
    confirm(&second, &value);
    // Reopening each app shows its own confirmed entry, not the other's.
    open(&mut first).unwrap();
    assert_eq!(hosted(&first).value().select, ColorRangeSelect::Yellows);
    open(&mut second).unwrap();
    assert_eq!(hosted(&second).value().select, ColorRangeSelect::Blues);
}

fn confirm_red(app: &mut PhotocraftApp) {
    open(app).unwrap();
    sample(app, [5.0, 5.0], Mods::default());
    set_field(app, "fuzziness", json!(0.0));
    let value = hosted(app).value().clone();
    confirm(app, &value);
}

#[test]
fn plain_click_after_reopening_replaces_the_remembered_colour() {
    let mut app = app_with_doc();
    confirm_red(&mut app);
    open(&mut app).unwrap();
    assert_eq!(hosted(&app).value().samples.recorded_color_count(), 1);
    sample(&mut app, [25.0, 5.0], Mods::default());
    assert_eq!(hosted(&app).value().samples.recorded_color_count(), 0, "a plain click drops the remembered colours");
    let p = open_params(&app);
    assert!(p.get("addedLab").is_none(), "no remembered colour reaches the apply");
    assert_eq!(p["points"], json!([[25.0, 5.0]]));
    let doc = app.session.active().unwrap().doc.clone();
    let mask = proxy_mask(&app, &doc, 1, &p).unwrap();
    assert_eq!((mask[5 * 40 + 25], mask[5 * 40 + 5]), (1.0, 0.0), "only the newly picked blue");
}

#[test]
fn shift_click_after_reopening_extends_the_remembered_colours_in_order() {
    let mut app = app_with_doc();
    confirm_red(&mut app);
    open(&mut app).unwrap();
    sample(&mut app, [25.0, 5.0], Mods { shift: true, ..Mods::default() });
    assert_eq!(hosted(&app).value().samples.recorded_color_count(), 1, "Shift keeps the remembered colour");
    let p = open_params(&app);
    let added = p["addedLab"].as_array().expect("remembered Lab colour");
    assert_eq!(added.len(), 1);
    assert!(added[0].as_array().unwrap()[2].as_f64().unwrap() > 0.0, "the remembered red comes first");
    assert_eq!(p["points"], json!([[25.0, 5.0]]));
    assert_eq!(p["order"], json!(["+", "+"]));
    let doc = app.session.active().unwrap().doc.clone();
    let mask = proxy_mask(&app, &doc, 1, &p).unwrap();
    assert_eq!((mask[5 * 40 + 5], mask[5 * 40 + 25]), (1.0, 1.0), "both the remembered red and the new blue");
}

#[test]
fn confirming_another_mode_keeps_confirmed_sample_colours() {
    let mut app = app_with_doc();
    confirm_red(&mut app);
    open(&mut app).unwrap();
    set_field(&mut app, "select", json!("yellows"));
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    let remembered = remembered_of(&app).expect("Yellows confirmation remembered");
    assert_eq!(remembered.value.select, ColorRangeSelect::Yellows);
    assert_eq!(remembered.added.len(), 1, "the Sampled colour survives a Yellows confirmation");
    assert!(remembered.subtracted.is_empty());
    assert_eq!(remembered.order, vec![true]);
    open(&mut app).unwrap();
    let p = open_params(&app);
    assert!(p.get("addedLab").is_none() && p.get("points").is_none(), "Yellows params carry no Sampled colours");
    assert_eq!(hosted(&app).value().samples.recorded_color_count(), 1);
    set_field(&mut app, "select", json!("sampledColors"));
    let p = open_params(&app);
    let added = p["addedLab"].as_array().expect("original colour back in Sampled");
    assert_eq!(added.len(), 1);
    assert!(added[0].as_array().unwrap()[2].as_f64().unwrap() > 0.0, "the original red, not a Sampled parameter from Yellows");
    assert_eq!(p["order"], json!(["+"]));
    let doc = app.session.active().unwrap().doc.clone();
    let mask = proxy_mask(&app, &doc, 1, &p).unwrap();
    assert_eq!((mask[5 * 40 + 5], mask[5 * 40 + 25]), (1.0, 0.0), "returning to Sampled selects the original red only");
}

#[test]
fn carried_add_then_subtract_and_shift_add_keep_order_on_reopening() {
    let mut app = app_with_doc();
    confirm_red(&mut app);
    open(&mut app).unwrap();
    sample(&mut app, [5.0, 20.0], Mods { alt: true, ..Mods::default() });
    sample(&mut app, [25.0, 5.0], Mods { shift: true, ..Mods::default() });
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    open(&mut app).unwrap();
    assert!(hosted(&app).value().samples.order().is_some_and(|order| order.is_empty()), "reopening starts with no stale point order");
    let p = open_params(&app);
    let added = p["addedLab"].as_array().expect("added Lab colours");
    let subtracted = p["subtractedLab"].as_array().expect("subtracted Lab colours");
    assert_eq!(added.len(), 2);
    assert_eq!(subtracted.len(), 1);
    assert!(added[0].as_array().unwrap()[2].as_f64().unwrap() > 0.0, "carried red comes first");
    assert!(added[1].as_array().unwrap()[2].as_f64().unwrap() < 0.0, "Shift-Add blue comes last");
    assert!(subtracted[0].as_array().unwrap()[0].as_f64().unwrap() < 10.0, "Subtract black comes between");
    assert_eq!(p["order"], json!(["+", "-", "+"]));
    let doc = app.session.active().unwrap().doc.clone();
    let mask = proxy_mask(&app, &doc, 1, &p).unwrap();
    assert_eq!((mask[5 * 40 + 5], mask[5 * 40 + 25], mask[20 * 40 + 5]), (1.0, 1.0, 0.0), "carried Add, Subtract and Shift-Add reach the preview in order");
}

#[test]
fn alt_reset_restores_the_opening_state() {
    let mut h = harness(app_with_doc());
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    set(&mut h, "select", json!("yellows"));
    set(&mut h, "invert", json!(true));
    ok(&mut h);
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    set(&mut h, "select", json!("blues"));
    set(&mut h, "invert", json!(false));
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(4);
    let v = hosted(h.state()).value().clone();
    assert_eq!((v.select, v.invert), (ColorRangeSelect::Yellows, true), "Alt+Reset returns to the dialog-opening state");
}

#[test]
fn failed_ui_apply_leaves_the_prior_confirmed_memory() {
    let mut h = harness(app_with_doc());
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    set(&mut h, "select", json!("yellows"));
    ok(&mut h);
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    set(&mut h, "select", json!("blues"));
    h.state_mut().run("file.close", json!({"document": 0})).unwrap();
    ok(&mut h);
    assert_eq!(remembered_of(h.state()).map(|r| r.value.select), Some(ColorRangeSelect::Yellows), "the failed apply stored nothing");
}

#[test]
fn untagged_document_uses_the_session_working_space_when_remembering() {
    use photocraft_engine::color_cmds::ColorExt;
    // Untagged RGB document in a session whose working RGB is linear-sRGB: the composite is
    // linear, not the free default sRGB. Left pixel is the linear value 0.5 red; the right
    // pixel is that same colour as encoded in sRGB. Instant (point) selection reads the
    // working space, so the remembered Lab must too: remembering as sRGB would select the
    // right pixel and miss the left one on reopening.
    let mut doc = Document::with_background("untagged", Size::new(40, 30), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut encoded = [0.0f32; 3];
    let _ = craft::cms::cached(craft::cms::Builtin::LinearSrgb.profile(), craft::cms::Builtin::Srgb.profile(), craft::cms::TransformOptions::default()).unwrap().eval(&[0.5, 0.0, 0.0], &mut encoded);
    let bg = doc.layers[0].surface_mut().unwrap();
    bg.fill_rect(GRect::new(0, 0, 20, 15), &[0.5, 0.0, 0.0, 1.0]);
    bg.fill_rect(GRect::new(20, 0, 40, 15), &[encoded[0], encoded[1], encoded[2], 1.0]);
    let mut s = photocraft_engine::Session::new();
    s.add_document(doc, None);
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    app.session.color_mut().settings.working_rgb = "linear-srgb".into();
    assert_ne!(
        app.session.color().composite_profile(&app.session.active().unwrap().doc).content_hash(),
        photocraft_engine::color_cmds::composite_profile(&app.session.active().unwrap().doc).content_hash(),
        "the session composite honours the non-default working space, the free one does not"
    );
    open(&mut app).unwrap();
    sample(&mut app, [5.0, 5.0], Mods::default());
    set_field(&mut app, "fuzziness", json!(0.0));
    let doc_now = app.session.active().unwrap().doc.clone();
    let initial = proxy_mask(&app, &doc_now, 1, &open_params(&app)).unwrap();
    assert_eq!((initial[5 * 40 + 5], initial[5 * 40 + 25]), (1.0, 0.0), "instant selection reads the working space");
    let value = hosted(&app).value().clone();
    confirm(&app, &value);
    open(&mut app).unwrap();
    let p = open_params(&app);
    let mut lab = [0.0f32; 3];
    let _ = craft::cms::cached(craft::cms::Builtin::LinearSrgb.profile(), craft::cms::Builtin::LabD50.profile(), craft::cms::TransformOptions::default()).unwrap().eval(&[0.5, 0.0, 0.0], &mut lab);
    let expected = [lab[0] * 100.0, lab[1] * 255.0 - 128.0, lab[2] * 255.0 - 128.0];
    let remembered = p["addedLab"][0].as_array().expect("remembered Lab colour").iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
    assert!(remembered.iter().zip(expected).all(|(got, want)| (got - f64::from(want)).abs() < 1.5), "remembered Lab {remembered:?} is the working-space (linear) Lab {expected:?}");
    let doc_now = app.session.active().unwrap().doc.clone();
    let mask = proxy_mask(&app, &doc_now, 1, &p).unwrap();
    assert_eq!((mask[5 * 40 + 5], mask[5 * 40 + 25]), (1.0, 0.0), "remembered selection equals the initial selection on the unchanged document");
}
