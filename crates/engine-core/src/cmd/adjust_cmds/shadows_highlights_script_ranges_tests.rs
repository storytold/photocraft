//! #26563: script ranges for the command, smart filters and action steps.
//! Only the Color endpoints, Midtone limit and Black Clip comparison have reference measurements here.

use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt;

const SH: &str = "image.adjustments.shadowsHighlights";

/// The colour patch the reference was measured on, (60, 20, 20).
fn patch(x: i32, y: i32) -> [f32; 4] {
    // Black and white samples keep the default RGB stretch at 0..1, as on the full test chart.
    match (x, y) {
        (60, 8) => [0.0, 0.0, 0.0, 1.0],
        (61, 8) => [1.0; 4],
        _ => [60.0 / 255.0, 20.0 / 255.0, 20.0 / 255.0, 1.0],
    }
}

/// A darker patch of the same hue, which Shadows 100 lifts by most of its luma.
fn dark_patch(_: i32, _: i32) -> [f32; 4] {
    [15.0 / 255.0, 5.0 / 255.0, 5.0 / 255.0, 1.0]
}

/// Eight flat grey stripes, 8 px wide: 0 16 48 80 128 176 224 255.
fn greys(x: i32, _: i32) -> [f32; 4] {
    const LEVELS: [f32; 8] = [0.0, 16.0, 48.0, 80.0, 128.0, 176.0, 224.0, 255.0];
    let v = LEVELS[(x / 8).clamp(0, 7) as usize] / 255.0;
    [v, v, v, 1.0]
}

/// The colour patch on the left half, the grey stripes on the right.
fn mixed(x: i32, y: i32) -> [f32; 4] {
    if x < 32 { patch(x, y) } else { greys(x - 32, y) }
}

fn paint(s: &mut Session, f: fn(i32, i32) -> [f32; 4]) {
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                data.extend(photocraft_raster::from_rgba(&fmt, f(x, y)));
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
}

/// A 64 x 16 RGB 8-bit document whose Background is painted with `f`.
fn doc(f: fn(i32, i32) -> [f32; 4]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 16})).unwrap();
    paint(&mut s, f);
    s
}

/// The same picture on a pixel layer converted to a smart object, over a white Background.
fn smart_doc(f: fn(i32, i32) -> [f32; 4]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, f);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

/// The composite after Shadows 100 (unless `extra` sets it) with `extra` on a fresh document painted with `f`.
fn applied(f: fn(i32, i32) -> [f32; 4], extra: Value) -> Vec<[f32; 4]> {
    let mut s = doc(f);
    s.execute(SH, with_shadows(extra)).unwrap();
    flat(&s)
}

fn with_shadows(mut extra: Value) -> Value {
    extra.as_object_mut().unwrap().entry("shadowAmount").or_insert(json!(100));
    extra
}

fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

/// Red minus green of the patch's middle pixel: its colour difference.
fn red_over_green(px: &[[f32; 4]]) -> f32 {
    let q = px[8 * 64 + 16];
    q[0] - q[1]
}

/// The pixels a clip took to black: a red, green and blue at most 3 levels.
fn blacks(px: &[[f32; 4]]) -> usize {
    px.iter().filter(|q| q[..3].iter().all(|&c| c <= 3.0 / 255.0)).count()
}

#[test]
fn color_past_100_is_used_as_given_and_stays_finite() {
    let down = red_over_green(&applied(patch, json!({"color": -100})));
    let far_down = red_over_green(&applied(patch, json!({"color": -300})));
    assert!(down > 0.0, "Color -100 keeps the patch red: {down}");
    // The reference turns the hue over at -300 (104/106/106 against -100's 111/103/103).
    assert!(far_down < down, "Color -300 goes past -100: {far_down} against {down}");

    // At Shadows 100 the gain reaches the gamut edge before +300, so a lighter lift shows all of the gain past 100.
    let up = red_over_green(&applied(patch, json!({"color": 100, "shadowAmount": 20})));
    let far_up = red_over_green(&applied(patch, json!({"color": 300, "shadowAmount": 20})));
    // The reference saturates further at +300 (255/43/43 against +100's 222/55/55).
    assert!(far_up > up, "Color +300 goes past +100: {far_up} against {up}");

    for color in [-1e9, -1000.0, 1000.0, 1e9] {
        let px = applied(patch, json!({"color": color}));
        assert!(px.iter().all(|q| q.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c))), "Color {color} stays in range");
    }
}

#[test]
fn clips_past_50_clip_more_and_a_negative_clip_acts_as_none() {
    let at_50 = blacks(&applied(greys, json!({"blackClip": 50})));
    let at_70 = blacks(&applied(greys, json!({"blackClip": 70})));
    assert!(at_70 > at_50, "Black clip 70 clips more than 50: {at_70} against {at_50} black pixels");

    let white_50 = applied(greys, json!({"whiteClip": 50}));
    let white_70 = applied(greys, json!({"whiteClip": 70}));
    assert!(max_diff(&white_50, &white_70) > 1e-3, "White clip 70 is not held at 50");

    for key in ["blackClip", "whiteClip"] {
        let negative = applied(greys, json!({key: -3}));
        let zero = applied(greys, json!({key: 0}));
        assert!(max_diff(&negative, &zero) < 1e-6, "{key} -3 acts as 0");
    }
}

#[test]
fn midtone_past_100_still_acts_as_100() {
    let at_100 = applied(mixed, json!({"midtone": 100}));
    let at_300 = applied(mixed, json!({"midtone": 300}));
    assert!(max_diff(&at_100, &at_300) < 1e-6, "Midtone 300 gives the Midtone 100 result");
}

#[test]
fn a_smart_filter_keeps_the_scripted_values() {
    let wide = json!({"color": -300, "blackClip": 70});
    let clamped = json!({"color": -100, "blackClip": 50});
    let smart = |p: &Value| {
        let mut s = smart_doc(mixed);
        s.execute(SH, with_shadows(p.clone())).unwrap();
        flat(&s)
    };
    let destructive = |p: &Value| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 16, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        paint(&mut s, mixed);
        s.execute(SH, with_shadows(p.clone())).unwrap();
        flat(&s)
    };
    let filtered = smart(&wide);
    assert!(max_diff(&filtered, &destructive(&wide)) < 2.0 / 255.0, "the smart filter renders what the command bakes in");
    assert!(max_diff(&filtered, &smart(&clamped)) > 1e-3, "the smart filter does not clamp Color and Black clip");

    // Check Color on its own so the clip cannot account for the difference.
    let color_only = smart(&json!({"color": -300, "blackClip": 0, "whiteClip": 0}));
    let color_clamped = smart(&json!({"color": -100, "blackClip": 0, "whiteClip": 0}));
    assert!(red_over_green(&color_only) < red_over_green(&color_clamped), "the smart filter does not clamp Color");
}

#[test]
fn a_stored_70_60_filter_keeps_the_50_50_median_split() {
    let mut s = smart_doc(greys);
    s.execute(SH, with_shadows(json!({"blackClip": 50, "whiteClip": 50}))).unwrap();
    let split = flat(&s);
    assert_eq!(split[31], [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(split[32], [1.0; 4]);

    // Edit the stored JSON without passing the new clip values to the adjustment command.
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"blackClip": 70, "whiteClip": 60}})).unwrap();
    let st = s.active().unwrap();
    let photocraft_doc::LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a smart object") };
    assert_eq!(sm.smart_filters[0].params["blackClip"], 70);
    assert_eq!(sm.smart_filters[0].params["whiteClip"], 60);
    assert_eq!(flat(&s), split);
}

#[test]
fn a_played_action_step_keeps_the_scripted_values() {
    let wide = with_shadows(json!({"color": -300, "midtone": 300, "blackClip": 70, "whiteClip": -3}));
    let mut s = doc(mixed);
    s.execute("actions.record", json!({"name": "Script ranges"})).unwrap();
    s.execute(SH, wide.clone()).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let direct = flat(&s);
    let saved = s.execute("actions.save", json!({"action": "Script ranges"})).unwrap();
    assert_eq!(saved["skipped"], json!([]));
    let mut s = doc(mixed);
    let loaded = s.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    assert_eq!(loaded["unsupported"], json!([]));
    let action = s.actions().list.actions().iter().find(|a| a.name == "Script ranges").unwrap();
    assert_eq!(action.steps.len(), 1);
    assert_eq!(action.steps[0].command, SH);
    for key in ["color", "midtone", "blackClip", "whiteClip"] {
        assert_eq!(action.steps[0].params[key].as_f64(), wide[key].as_f64(), "{key}");
    }
    let played = s.execute("actions.play", json!({"action": "Script ranges"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(max_diff(&flat(&s), &direct) < 1e-6, "the played step applies what the command did");
    let clamped = applied(mixed, json!({"color": -100, "midtone": 100, "blackClip": 50, "whiteClip": 0}));
    assert!(max_diff(&direct, &clamped) > 1e-3, "and that is not the clamped result");

    // The same without a clip, where only Color tells the two apart.
    let mut s = doc(mixed);
    s.execute("actions.record", json!({"name": "Color only"})).unwrap();
    s.execute(SH, with_shadows(json!({"color": -300, "blackClip": 0, "whiteClip": 0}))).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Color only"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let color_clamped = applied(mixed, json!({"color": -100, "blackClip": 0, "whiteClip": 0}));
    assert!(red_over_green(&flat(&s)) < red_over_green(&color_clamped), "the played step does not clamp Color");
}

/// The patch's middle pixel in 8-bit levels.
fn levels(px: &[[f32; 4]]) -> [f32; 3] {
    let q = px[8 * 64 + 16];
    [q[0] * 255.0, q[1] * 255.0, q[2] * 255.0]
}

fn near(got: [f32; 3], want: [f32; 3]) -> bool {
    got.iter().zip(want).all(|(g, w)| (g.round() - w).abs() <= 3.0)
}

#[test]
fn color_minus_300_turns_the_hue_over_and_the_dialog_range_stops_at_grey() {
    // The reference's results on (60, 20, 20) at Shadows 100 (#26563), within the issue's 3 levels.
    let far_down = applied(patch, json!({"color": -300}));
    assert!(red_over_green(&far_down) < 0.0, "Color -300 turns red towards cyan: {:?}", levels(&far_down));
    assert!(near(levels(&far_down), [104.0, 106.0, 106.0]), "Color -300: {:?}", levels(&far_down));
    let far_up = applied(patch, json!({"color": 300}));
    assert!(near(levels(&far_up), [255.0, 43.0, 43.0]), "Color +300: {:?}", levels(&far_up));

    // Nothing jumps where the dialog's range ends.
    let step = max_diff(&applied(patch, json!({"color": -100})), &applied(patch, json!({"color": -101})));
    assert!(step < 2.0 / 255.0, "Color -101 is next to -100: {step}");

    // Inside the dialog's range the gain stops at grey, however strong the lift; past it the hue turns over.
    let dark = red_over_green(&applied(dark_patch, json!({"color": -100, "blackClip": 0, "whiteClip": 0})));
    assert!(dark >= 0.0, "Color -100 does not turn the hue over: {dark}");
    let dark_far = red_over_green(&applied(dark_patch, json!({"color": -300, "blackClip": 0, "whiteClip": 0})));
    assert!(dark_far < dark, "Color -300 goes past -100 on a strongly lifted patch: {dark_far} against {dark}");
}
