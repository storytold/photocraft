use craft::keymap::{Mods, Platform};
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use egui_kittest::{Harness, kittest::Queryable as _};
use serde_json::{Value, json};

use super::*;
use crate::filter_dialog::open;

/// 40 × 30 on one layer: red (0..20, 0..15), blue (20..40, 0..15), black and white below.
fn app_with_doc() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ffffff"})).unwrap();
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    for (rect, color) in [([0, 0, 20, 15], "#ff0000"), ([20, 0, 20, 15], "#0000ff"), ([0, 15, 20, 15], "#000000")] {
        app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        app.run("edit.fill", json!({"color": color})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn mods(m: egui::Modifiers) -> Mods {
    Mods::from_egui(&m, Platform::current())
}

/// A plain or modified click on the canvas while the dialog is open.
fn canvas_click(app: &mut PhotocraftApp, x: f64, y: f64, m: egui::Modifiers) -> bool {
    let consumed = crate::dialogs::canvas_input::pick_dropper(app, [x, y], mods(m));
    passes(app, 1);
    consumed
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone()
}

/// The dialog's values as JSON, to compare two of them.
fn json_of(app: &PhotocraftApp, id: DialogId) -> Value {
    serde_json::to_value(fields_of(app, id)).unwrap()
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: FieldValue) {
    app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).expect("open dialog").set_field(key, value);
}

/// The Selection view as the thumbnail draws it, after a pass: its grey levels (0..1) and size.
fn mask_values(app: &mut PhotocraftApp) -> Result<(Vec<f32>, [usize; 2]), String> {
    passes(app, 1);
    let p = app.ctx().data(|d| d.get_temp::<Pictures>(pictures_id())).ok_or("no pictures")?;
    let mask = p.mask.ok_or("no mask yet")??;
    Ok((mask.pixels.iter().map(|c| f32::from(c.r()) / 255.0).collect(), mask.size))
}

/// #6281: Selection shows the sampled red as changed and the rest as unchanged.
#[test]
fn selection_whites_out_the_sampled_colour_only() {
    let mut app = app_with_doc();
    open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);
    assert!(canvas_click(&mut app, 5.0, 5.0, egui::Modifiers::NONE));
    let (mask, [w, _]) = mask_values(&mut app).unwrap();
    assert!(mask[5 * w + 5] > 0.9, "red is changed: {}", mask[5 * w + 5]);
    assert!(mask[5 * w + 25] < 0.1, "blue is not: {}", mask[5 * w + 25]);
    assert!(mask[20 * w + 5] < 0.1, "black is not: {}", mask[20 * w + 5]);
}

/// The thumbnail shows what OK changes, pixel for pixel at full size, for one colour, Localized
/// Color Clusters, and added and subtracted samples.
#[test]
fn selection_matches_what_ok_changes() {
    for clicks in [
        vec![([5.0, 5.0], egui::Modifiers::NONE)],
        vec![([5.0, 5.0], egui::Modifiers::NONE), ([25.0, 5.0], egui::Modifiers::SHIFT)],
        vec![([5.0, 5.0], egui::Modifiers::NONE), ([25.0, 5.0], egui::Modifiers::SHIFT), ([25.0, 5.0], egui::Modifiers::ALT)],
    ] {
        for localized in [false, true] {
            let mut app = app_with_doc();
            let id = open(&mut app, REPLACE_COLOR).unwrap();
            passes(&mut app, 2);
            for (at, m) in &clicks {
                assert!(canvas_click(&mut app, at[0], at[1], *m));
            }
            set(&mut app, id, "localized", localized.into());
            set(&mut app, id, "range", 30.0.into());
            set(&mut app, id, "fuzziness", 10.0.into());
            set(&mut app, id, "lightness", (-100.0).into());
            let (mask, [w, h]) = mask_values(&mut app).unwrap();
            assert_eq!([w, h], [40, 30], "a small document is judged at full size");
            let before = app.session.active().unwrap().doc.clone();
            let ctx = app.ctx().clone();
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
            let after = app.session.active().unwrap().doc.clone();
            let (b, a) = (before.layers[0].surface().unwrap(), after.layers[0].surface().unwrap());
            for y in 0..30u32 {
                for x in 0..40u32 {
                    let changed = (0..3).any(|c| (b.rgba(x as i32, y as i32)[c] - a.rgba(x as i32, y as i32)[c]).abs() > 1.0 / 255.0);
                    let shown = mask[y as usize * w + x as usize] > 0.5 / 255.0;
                    assert_eq!(shown, changed, "({x}, {y}) for {clicks:?}, localized {localized}");
                }
            }
        }
    }
}

/// OK blends its edit through the selection, so Selection shows only the selected part of what
/// matches, and what is selected only in part as grey.
#[test]
fn selection_limits_what_the_thumbnail_shows() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ff0000"})).unwrap();
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 30})).unwrap();
    open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);
    assert!(canvas_click(&mut app, 5.0, 5.0, egui::Modifiers::NONE));
    let (mask, [w, _]) = mask_values(&mut app).unwrap();
    assert!(mask[5 * w + 5] > 0.9, "selected and matching: {}", mask[5 * w + 5]);
    assert!(mask[5 * w + 30] < 0.1, "matching but not selected: {}", mask[5 * w + 30]);
}

/// With a layer mask targeted, Selection judges the mask's pixels, as OK does, not the layer's.
#[test]
fn a_targeted_layer_mask_is_what_the_thumbnail_judges() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ff0000"})).unwrap();
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    set(&mut app, id, "target", FieldValue::Json(json!("mask")));
    set(&mut app, id, "color", FieldValue::Color([1.0, 1.0, 1.0]));
    passes(&mut app, 2);
    let (mask, _) = mask_values(&mut app).unwrap();
    assert!(mask.iter().all(|&v| v > 0.9), "the white mask matches white");
    set(&mut app, id, "color", FieldValue::Color([1.0, 0.0, 0.0]));
    let (mask, _) = mask_values(&mut app).unwrap();
    assert!(mask.iter().all(|&v| v < 0.1), "the red layer is not what OK reads");
}

/// An alpha channel or Quick Mask targeted in the Channels panel is what OK edits, so it is what
/// Selection judges, also when the target changes while the dialog is open.
#[test]
fn a_targeted_channel_or_quick_mask_is_what_the_thumbnail_judges() {
    for quick_mask in [false, true] {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 40, "height": 30, "background": "#ff0000"})).unwrap();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        // The left half is selected: white in the saved channel or the Quick Mask, black beside it.
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 30})).unwrap();
        if !quick_mask {
            app.run("select.saveSelection", json!({})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
        }
        let id = open(&mut app, REPLACE_COLOR).unwrap();
        set(&mut app, id, "color", FieldValue::Color([1.0, 1.0, 1.0]));
        set(&mut app, id, "lightness", (-100.0).into());
        passes(&mut app, 2);
        if quick_mask {
            app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        } else {
            let (mask, _) = mask_values(&mut app).unwrap();
            assert!(mask.iter().all(|&v| v < 0.1), "the red layer does not match white");
            app.run("channel.target", json!({"channel": 0})).unwrap();
        }
        let (mask, [w, h]) = mask_values(&mut app).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        let after = app.session.active().unwrap().doc.clone();
        let edited = |d: &Document| if quick_mask { d.quick_mask.as_ref().unwrap().surface.clone() } else { d.channels[0].surface.clone() };
        let (b, a) = (edited(&before), edited(&after));
        for y in 0..h {
            for x in 0..w {
                let changed = (b.rgba(x as i32, y as i32)[0] - a.rgba(x as i32, y as i32)[0]).abs() > 1.0 / 255.0;
                let shown = mask[y * w + x] > 0.5 / 255.0;
                assert_eq!(shown, changed, "({x}, {y}), Quick Mask {quick_mask}");
            }
        }
        assert!(mask.iter().any(|&v| v > 0.9) && mask.iter().any(|&v| v < 0.1), "half of it matches white, Quick Mask {quick_mask}");
    }
}

/// Clicking the thumbnail samples like a click on the image; Shift adds.
#[test]
fn clicking_the_thumbnail_samples() {
    let mut app = app_with_doc();
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);
    assert!(click(&mut app, id, [25.0, 5.0], mods(egui::Modifiers::NONE)));
    passes(&mut app, 1);
    assert_eq!(fields_of(&app, id).color("color"), Some([0.0, 0.0, 1.0]));
    assert_eq!(json_of(&app, id)["points"], json!([[25.0, 5.0]]));
    assert!(click(&mut app, id, [5.0, 5.0], mods(egui::Modifiers::SHIFT)));
    assert_eq!(json_of(&app, id)["points"], json!([[25.0, 5.0], [5.0, 5.0]]), "Shift added a sample");
}

/// With no eyedropper armed, a plain click on the thumbnail samples, and arms the Eyedropper.
#[test]
fn a_plain_click_samples_when_no_eyedropper_is_armed() {
    let mut app = app_with_doc();
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);
    set(&mut app, id, SAMPLE_TOOL, "".into());
    assert!(click(&mut app, id, [25.0, 5.0], mods(egui::Modifiers::NONE)));
    passes(&mut app, 1);
    assert_eq!(fields_of(&app, id).color("color"), Some([0.0, 0.0, 1.0]));
    assert_eq!(fields_of(&app, id).text(SAMPLE_TOOL), Some("sample"));
}

/// A click with nothing to sample, over transparency or off the image, leaves every value as it
/// was, the armed eyedropper included, both with Add to Sample armed and with none armed (the case
/// a plain click would arm the Eyedropper for).
#[test]
fn a_click_that_samples_nothing_keeps_the_armed_tool() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 30})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);
    for armed in ["add", ""] {
        set(&mut app, id, SAMPLE_TOOL, armed.into());
        let kept = json_of(&app, id);
        for at in [[30.0, 5.0], [-3.0, 5.0]] {
            assert!(!click(&mut app, id, at, mods(egui::Modifiers::NONE)), "armed {armed:?}, {at:?}");
            assert_eq!(json_of(&app, id), kept, "armed {armed:?}, {at:?}");
        }
    }
    // Over the red, with Add to Sample armed, the click adds the point.
    set(&mut app, id, SAMPLE_TOOL, "add".into());
    let before = json_of(&app, id)["points"].as_array().map_or(0, Vec::len);
    assert!(click(&mut app, id, [5.0, 5.0], mods(egui::Modifiers::NONE)));
    assert_eq!(fields_of(&app, id).text(SAMPLE_TOOL), Some("add"));
    assert_eq!(json_of(&app, id)["points"].as_array().map_or(0, Vec::len), before + 1, "the armed Add to Sample added");
}

/// A big document is judged on a reduced copy, and the view is not a command param.
#[test]
fn big_documents_are_reduced_and_the_view_is_not_a_param() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 1600, "height": 900, "background": "#ff0000"})).unwrap();
    let mut app = PhotocraftApp::new(s, crate::Services::default());
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);
    assert!(canvas_click(&mut app, 10.0, 10.0, egui::Modifiers::NONE));
    set(&mut app, id, VIEW, "image".into());
    let (mask, [w, h]) = mask_values(&mut app).unwrap();
    assert!(w < 1600 && h < 900 && w * 900 == h * 1600, "reduced, same shape: {w}×{h}");
    assert!(mask.iter().all(|&v| v > 0.9));
    assert!(crate::filter_dialog::command_params(REPLACE_COLOR, &fields_of(&app, id)).get(VIEW).is_none());
}

/// A thumbnail showing an error still samples.
#[test]
fn a_thumbnail_showing_an_error_still_samples() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 40, "height": 40, "background": "#ff0000"})).unwrap();
    let app = PhotocraftApp::new(s, crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = open(h.state_mut(), REPLACE_COLOR).unwrap();
    set(h.state_mut(), id, "labMinimum", FieldValue::Json(json!([0.0, -10.0, -10.0])));
    // The taller dialog takes a few passes to reach its full height: step until the message
    // keeps its place between two passes.
    let mut error = None;
    let mut last = None;
    let mut settled = false;
    for _ in 0..30 {
        h.run_steps(1);
        let mask = h.ctx.data(|d| d.get_temp::<Pictures>(pictures_id())).and_then(|p| p.mask);
        error = mask.and_then(Result::err);
        let at = error.as_deref().and_then(|e| h.query_by_label(e)).map(|n| n.rect());
        if at.is_some() && at == last {
            settled = true;
            break;
        }
        last = at;
    }
    assert!(settled, "the thumbnail's message never stopped moving");
    let error = error.expect("recorded Lab bounds cannot be judged");
    // The message lies on the thumbnail, so a click on it is a click on the thumbnail.
    h.get_by_label(&error).click();
    h.run_steps(3);
    assert_eq!(fields_of(h.state(), id).color("color"), Some([1.0, 0.0, 0.0]), "the click sampled the red");
}

/// Values the matcher can't judge (recorded Lab bounds) are an error the thumbnail shows, never a
/// panic.
#[test]
fn values_it_cannot_judge_are_an_error() {
    let mut app = app_with_doc();
    let id = open(&mut app, REPLACE_COLOR).unwrap();
    passes(&mut app, 2);
    set(&mut app, id, "labMinimum", FieldValue::Json(json!([0.0, -10.0, -10.0])));
    assert!(mask_values(&mut app).is_err());
}
