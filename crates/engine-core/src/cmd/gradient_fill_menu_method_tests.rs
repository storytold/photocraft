//! #27124: Layer > New Fill Layer > Gradient stores the Smooth method when no `method` or `smoothness` is given, as a
//! layer drawn with the Gradient tool does. A step recorded from it carries the method; a step without one plays the
//! plain stops, as before. Colours the Smooth bake can't hold keep their plain stops too.

use craft_psd::atn;
use craft_psd::descriptor::{Descriptor, Value as D};
use photocraft_doc::{Document, Fill, LayerContent};
use serde_json::{Value, json};

use super::{GET, SET};
use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const MENU: &str = "layer.newFillLayer.gradient";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 20, "background": "white"})).unwrap();
    s
}

fn black_to_white(more: Value) -> Value {
    let mut p = json!({"from": "#000000", "to": "#ffffff", "angle": 0, "dither": false});
    p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    p
}

fn made(p: Value) -> Session {
    let mut s = session();
    s.execute(MENU, p).unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// The document's only gradient fill.
fn fill(doc: &Document) -> &Fill {
    let fills = doc.walk().into_iter().find_map(|(_, _, l)| match &l.content {
        LayerContent::Fill(f @ Fill::Gradient { .. }) => Some(f),
        _ => None,
    });
    fills.expect("a gradient fill layer")
}

fn method(f: &Fill) -> Option<&str> {
    match f {
        Fill::Gradient { interpolation, .. } => interpolation.as_ref().map(|i| i.method.as_str()),
        _ => None,
    }
}

/// The middle row as drawn.
fn pixels(doc: &Document) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(doc).px[1000..1100].to_vec()
}

/// The red of the middle row, 0..255.
fn row(doc: &Document) -> Vec<f32> {
    photocraft_compose::flatten(doc).px[1000..1100].iter().map(|p| p[0] * 255.0).collect()
}

#[test]
fn the_new_layer_reports_the_smooth_method() {
    for p in [
        json!({}),
        json!({"method": null, "smoothness": null}),
        json!({"from": "#000000", "to": "#ffffff"}),
        json!({"stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]], "midpoints": [0.3, 0.5]}),
        json!({"transparency": [[0, 100], [1, 40]]}),
    ] {
        let mut s = made(p.clone());
        assert_eq!(s.execute(GET, json!({})).unwrap()["method"], "smooth", "{p}");
    }
}

#[test]
fn a_narrow_white_band_between_smooth_samples_stays_visible() {
    let mut p = json!({"stops": [[0, "#000000"], [0.5, "#000000"], [0.501, "#ffffff"], [0.502, "#000000"], [1, "#000000"]], "angle": 0, "dither": false});
    let s = made(p.clone());
    let ramp = photocraft_compose::gradient_fill::Ramp::new(fill(doc(&s))).unwrap();
    let red = |t| ramp.sample(t)[0];
    assert!(red(0.501) > 0.99 && red(0.5) < 0.01 && red(0.502) < 0.01, "expected a white band, got {}", red(0.501));

    p["method"] = json!("smooth");
    assert_eq!(method(fill(doc(&made(p)))), Some("smooth"));
}

#[test]
fn the_pixels_are_those_of_the_smooth_method_set_afterwards() {
    let new = row(doc(&made(black_to_white(json!({})))));
    let mut s = made(black_to_white(json!({"method": "classic"})));
    let straight = row(doc(&s));
    s.execute(SET, json!({"method": "smooth"})).unwrap();
    assert_eq!(new, row(doc(&s)));
    assert!(new[25] + 20.0 < straight[25], "darker than the straight ramp a quarter along: {} and {}", new[25], straight[25]);
}

#[test]
fn a_given_method_wins_and_smoothness_alone_stays_classic() {
    for name in ["perceptual", "linear", "smooth"] {
        assert_eq!(method(fill(doc(&made(black_to_white(json!({"method": name})))))), Some(name));
    }
    assert_eq!(method(fill(doc(&made(black_to_white(json!({"method": "classic"})))))), None, "plain stops");
    let eased = made(black_to_white(json!({"smoothness": 100})));
    assert_eq!(method(fill(doc(&eased))), Some("classic"));
}

#[test]
fn the_method_survives_pcraft_and_psd() {
    for p in [json!({}), black_to_white(json!({}))] {
        let s = made(p.clone());
        let bytes = photocraft_format::save_to_bytes(doc(&s), &Default::default()).unwrap();
        let pcraft = photocraft_format::load_from_bytes(&bytes).unwrap();
        let out = photocraft_io::export(doc(&s), "psd", &Default::default()).unwrap();
        let psd = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
        for (back, format) in [(pcraft, "pcraft"), (psd, "psd")] {
            assert_eq!(method(fill(&back)), Some("smooth"), "{format} {p}");
            let worst = row(&back).iter().zip(row(doc(&s))).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst <= 1.0, "{format} {p}: off by {worst}");
        }
    }
}

/// Plays action "A" on a new document: the fill it makes.
fn play(s: &mut Session) -> Fill {
    s.execute("file.new", json!({"width": 100, "height": 20, "background": "white"})).unwrap();
    let r = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(r.get("failed").is_none(), "{r}");
    fill(doc(s)).clone()
}

/// Saves action "A" as `.atn` and loads it into another session.
fn through_atn(s: &mut Session) -> Session {
    let saved = s.execute("actions.save", json!({"action": "A"})).unwrap();
    assert_eq!(saved["skipped"], json!([]), "{saved}");
    let mut t = crate::session();
    let loaded = t.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    t
}

fn step(s: &Session) -> &ActionStep {
    &s.actions().list.actions()[0].steps[0]
}

#[test]
fn a_recorded_step_plays_as_smooth_and_keeps_that_through_an_atn_file() {
    for p in [
        json!({}),
        black_to_white(json!({})),
        json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": null}),
        json!({"from": "#ff0000", "to": "#0000ff", "style": "radial"}),
    ] {
        let mut s = session();
        s.execute("actions.record", json!({"name": "A"})).unwrap();
        s.execute(MENU, p.clone()).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let (recorded, look) = (fill(doc(&s)).clone(), row(doc(&s)));
        let played = play(&mut s);
        assert_eq!((method(&played), &played), (Some("smooth"), &recorded), "{p}");

        let mut t = through_atn(&mut s);
        assert_eq!((step(&t).command.as_str(), &step(&t).params["method"]), (MENU, &json!("smooth")), "{p}");
        // The file spells full opacity out as two stops, so the looks are compared; loaded steps save again.
        let mut again = through_atn(&mut t);
        for (from, s) in [("loaded from the .atn file", &mut t), ("saved again", &mut again)] {
            assert_eq!(method(&play(s)), Some("smooth"), "{p}: {from}");
            let worst = row(doc(s)).iter().zip(&look).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst <= 0.01, "{p}: {from}: off by {worst}");
        }
    }
}

#[test]
fn a_recorded_step_keeps_the_toolbox_colours_its_method_was_chosen_for() {
    let mut s = session();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    s.tools.background = [0.0, 0.0, 1.0, 1.0];
    s.execute("actions.record", json!({"name": "A"})).unwrap();
    s.execute(MENU, json!({"stops": [[0, "foreground"], [1, "background"]], "angle": 0, "dither": false})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let (recorded, look) = (fill(doc(&s)).clone(), pixels(doc(&s)));
    assert_eq!(step(&s).params["method"], "smooth");
    assert_eq!(step(&s).params["stops"], json!([[0, "#ff0000"], [1, "#0000ff"]]));

    // Colours with different alphas would not have got Smooth: the step must not take them.
    s.execute("file.new", json!({"width": 100, "height": 20, "background": "white"})).unwrap();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    s.tools.background = [0.0, 0.0, 1.0, 0.0];
    let r = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(r.get("failed").is_none(), "{r}");
    assert_eq!((fill(doc(&s)), pixels(doc(&s))), (&recorded, look));
}

#[test]
fn a_step_without_a_method_keeps_its_plain_stops() {
    for p in [
        black_to_white(json!({})),
        black_to_white(json!({"method": null, "smoothness": null})),
        json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "transparency": [[0, 100], [1, 0]]}),
        json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "style": "radial"}),
    ] {
        let mut s = crate::session();
        s.actions_mut().list.push(Action::new("A", vec![ActionStep::new(MENU, p.clone())])).unwrap();
        play(&mut s);
        let mut classic = p.clone();
        classic["method"] = json!("classic");
        let plain = pixels(doc(&made(classic)));
        assert_eq!(pixels(doc(&s)), plain, "{p}: the stops as they are");
        let mut t = through_atn(&mut s);
        assert_eq!(step(&t).params.get("method"), None, "{p}: the file says no method either");
        play(&mut t);
        assert_eq!(pixels(doc(&t)), plain, "{p}: loaded from the .atn file");
        if p.get("from").is_some() {
            let r = row(doc(&t));
            assert!((r[25] - 65.0).abs() <= 1.5, "a straight ramp a quarter along: {}", r[25]);
        }
    }
}

/// How the reference application writes the method was not measured: only the Make this program writes loads as Smooth.
/// A Set, and a Make that also has a Smoothness, stay kept steps.
#[test]
fn other_steps_with_the_smooth_method_stay_kept_steps() {
    let mut s = crate::session();
    s.actions_mut().list.push(Action::new("A", vec![ActionStep::new(MENU, black_to_white(json!({"method": "smooth"})))])).unwrap();
    let saved = s.execute("actions.save", json!({"action": "A"})).unwrap();
    let file = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
    let make = file.actions[0].items[0].clone();
    let object = |d: &Descriptor, key: &str| match d.get(key) {
        Some(D::Descriptor(d)) => d.clone(),
        other => panic!("{key}: {other:?}"),
    };
    let using = object(make.descriptor.as_ref().unwrap(), "Usng");
    let layer = object(&using, "Type");

    let mut smoothed = layer.clone();
    smoothed.items.retain(|(k, _)| !k.is("Grad"));
    let smoothed = smoothed.with("Grad", D::Descriptor(object(&layer, "Grad").with("Intr", D::Double(4096.0))));
    let mut smoothed_make = make.clone();
    let d = smoothed_make.descriptor.as_mut().unwrap();
    d.items.retain(|(k, _)| !k.is("Usng"));
    *d = d.clone().with("Usng", D::Descriptor(Descriptor::new("contentLayer").with("Type", D::Descriptor(smoothed))));

    // The Set of a plain gradient, with this gradient in its place.
    let plain = json!({"style": "linear", "stops": [[0, "#000000"], [1, "#ffffff"]], "transparency": [[0, 100], [1, 100]], "midpoints": []});
    let mut t = crate::session();
    t.actions_mut().list.push(Action::new("A", vec![ActionStep::new(SET, plain)])).unwrap();
    let saved = t.execute("actions.save", json!({"action": "A"})).unwrap();
    let mut set = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap().actions[0].items[0].clone();
    let d = set.descriptor.as_mut().unwrap();
    d.items.retain(|(k, _)| !k.is("T   "));
    *d = d.clone().with("T   ", D::Descriptor(layer));

    for (item, kept) in [(make, false), (smoothed_make, true), (set, true)] {
        let mut file = file.clone();
        file.actions[0].items = vec![item];
        let mut s = crate::session();
        s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(&atn::write(&file).unwrap())})).unwrap();
        let mapped = [MENU, SET].contains(&step(&s).command.as_str());
        assert_eq!(!mapped, kept, "{:?}", step(&s));
    }
}

/// Gradients whose colours the Smooth bake can't hold: a fade by the colours' alpha, and colours above 1 in a 32-bit
/// document. Each with the document's depth and the Foreground colour.
fn colours_smooth_cannot_hold() -> [(u32, [f32; 4], Value); 4] {
    let (black, bright) = ([0.0, 0.0, 0.0, 1.0], [4.0, 2.0, 1.0, 1.0]);
    [
        (8, black, json!({"from": "#000000ff", "to": "#ffffff00", "angle": 0, "dither": false})),
        (8, black, json!({"stops": [[0, [1, 0, 0, 1]], [1, [0, 0, 1, 0.2]]], "angle": 0, "dither": false})),
        (32, bright, json!({"angle": 0, "dither": false})),
        (32, black, json!({"from": [4, 2, 1], "to": "#000000", "angle": 0, "dither": false})),
    ]
}

fn session_at(depth: u32, foreground: [f32; 4]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 20, "depth": depth, "background": "white"})).unwrap();
    s.tools.foreground = foreground;
    s
}

/// The same call with the Classic method: how these gradients looked before Smooth was the default.
fn classic_of(depth: u32, foreground: [f32; 4], p: &Value) -> Session {
    let mut s = session_at(depth, foreground);
    let mut p = p.clone();
    p["method"] = json!("classic");
    s.execute(MENU, p).unwrap();
    s
}

#[test]
fn colours_the_smooth_method_cannot_hold_keep_their_look() {
    for (depth, foreground, p) in colours_smooth_cannot_hold() {
        let mut s = session_at(depth, foreground);
        s.execute(MENU, p.clone()).unwrap();
        let look = pixels(doc(&s));
        assert_eq!(look, pixels(doc(&classic_of(depth, foreground, &p))), "{p}");
        assert_eq!(s.execute(GET, json!({})).unwrap()["method"], Value::Null, "{p}");
        let step = look.windows(2).map(|w| (w[0][1] - w[1][1]).abs()).fold(0.0, f32::max);
        assert!(step < 0.05, "{p}: no hard edge: {step}");
        assert_eq!(depth == 32, look.iter().any(|c| c[0] > 2.0), "{p}: a bright colour stays bright");
    }
    // One alpha for every stop is no fade: the default method applies.
    assert_eq!(method(fill(doc(&made(json!({"from": "#00000080", "to": "#ffffff80"}))))), Some("smooth"));
}

#[test]
fn their_recorded_steps_play_back_the_same_pixels() {
    for (depth, foreground, p) in colours_smooth_cannot_hold() {
        let mut s = session_at(depth, foreground);
        s.execute("actions.record", json!({"name": "A"})).unwrap();
        s.execute(MENU, p.clone()).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        assert_eq!(step(&s).params.get("method"), None, "{p}: only a layer that got the method records it");
        let look = pixels(doc(&s));
        s.execute("file.new", json!({"width": 100, "height": 20, "depth": depth, "background": "white"})).unwrap();
        s.tools.foreground = [0.0, 1.0, 0.0, 1.0];
        let r = s.execute("actions.play", json!({"action": "A"})).unwrap();
        assert!(r.get("failed").is_none(), "{r}");
        assert_eq!(pixels(doc(&s)), look, "{p}");
    }
}

#[test]
fn they_look_the_same_after_pcraft_and_psd() {
    for (depth, foreground, p) in colours_smooth_cannot_hold() {
        let mut s = session_at(depth, foreground);
        s.execute(MENU, p.clone()).unwrap();
        let bytes = photocraft_format::save_to_bytes(doc(&s), &Default::default()).unwrap();
        assert_eq!(pixels(&photocraft_format::load_from_bytes(&bytes).unwrap()), pixels(doc(&s)), "pcraft {p}");
        let reopened = |s: &Session| {
            let out = photocraft_io::export(doc(s), "psd", &Default::default()).unwrap();
            pixels(&photocraft_io::import("x.psd", &out.bytes).unwrap().document)
        };
        let psd = reopened(&s);
        assert_eq!(psd, reopened(&classic_of(depth, foreground, &p)), "psd {p}");
        if depth == 8 {
            let worst = psd.iter().flatten().zip(pixels(doc(&s)).iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst <= 1.0 / 255.0, "psd {p}: off by {worst}");
        }
    }
}
