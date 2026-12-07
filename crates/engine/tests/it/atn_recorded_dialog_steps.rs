//! #17071: Save Actions keeps the Free Transform box and the Layer Style dialog's OK. The
//! steps here carry the params the app records for them (the box's `rect` and `quad`; the
//! dialog's `blendingOptions` and `effects`), and must save, load back and play the same.
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::{Value, json};

/// A 400×300 document with a painted layer over 100..300 × 80..200, active.
fn fixture() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Shape"})).unwrap();
    s.execute("select.rect", json!({"x": 100, "y": 80, "width": 200, "height": 120})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#cc3322"})).unwrap();
    s.execute("edit.fill", json!({"use": "foreground"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    (s, layer)
}

/// The corners of `rect` turned by `degrees` (clockwise on screen) about its centre and moved,
/// clockwise from the top left, as the Free Transform box commits them.
fn turned(rect: [f64; 4], degrees: f64, scale: [f64; 2], shift: [f64; 2]) -> Value {
    let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
    let (sin, cos) = degrees.to_radians().sin_cos();
    let corners = [[rect[0], rect[1]], [rect[2], rect[1]], [rect[2], rect[3]], [rect[0], rect[3]]];
    json!(
        corners
            .iter()
            .map(|[x, y]| {
                let (x, y) = ((x - cx) * scale[0], (y - cy) * scale[1]);
                [cx + shift[0] + x * cos - y * sin, cy + shift[1] + x * sin + y * cos]
            })
            .collect::<Vec<_>>()
    )
}

/// What the Layer Style dialog's OK runs for a new Drop Shadow (Multiply, black, 30 %, distance 0,
/// spread 0, size 40) with the Blending Options page as a new layer has it, `blending` merged in.
fn layer_style_ok(layer: LayerId, blending: Value) -> Value {
    let mut options = json!({
        "layer": layer.0, "blend": "Normal", "opacity": 100.0, "fillOpacity": 100.0, "channels": [true, true, true], "knockout": "none",
        "blendInteriorEffectsAsGroup": false, "blendClippedLayersAsGroup": true, "transparencyShapesLayer": true,
        "layerMaskHidesEffects": false, "vectorMaskHidesEffects": false,
        "blendIf": (0..4).map(|c| json!({"channel": c, "thisLayer": [0, 0, 255, 255], "underlying": [0, 0, 255, 255]})).collect::<Vec<_>>(),
    });
    for (k, v) in blending.as_object().unwrap() {
        options[k] = v.clone();
    }
    json!({
        "layer": layer.0,
        "blendingOptions": options,
        "effects": [{"kind": "dropShadow", "params": {
            "angle": 120.0, "antiAlias": false, "blend": "Multiply", "color": "#000000", "contour": "Linear", "distance": 0.0, "enabled": true,
            "knocksOut": true, "noise": 0.0, "opacity": 30.0, "size": 40.0, "spread": 0.0, "useGlobalLight": true,
        }}],
    })
}

/// Record `steps` as action "A", run on a fresh fixture.
/// A recorded step: its command and its params for the fixture's layer.
type Step<'a> = (&'a str, fn(LayerId) -> Value);

fn record(steps: &[Step<'_>]) -> Session {
    let (mut s, layer) = fixture();
    s.execute("actions.record", json!({"name": "A"})).unwrap();
    for (id, params) in steps {
        s.execute(id, params(layer)).unwrap();
    }
    s.execute("actions.stop", json!({})).unwrap();
    s
}

/// Save action "A" of `recorded` with no step left out, load the file into a fresh fixture and
/// play it there; play the recorded action on another. Returns (played as recorded, played from
/// the file, the loaded steps).
fn save_load_play(recorded: &mut Session) -> (Session, Session, Value) {
    let saved = recorded.execute("actions.save", json!({"action": "A"})).unwrap();
    assert_eq!(saved["skipped"], json!([]), "{saved}");
    let steps = recorded.execute("actions.get", json!({"action": "A"})).unwrap()["steps"].clone();

    let (mut native, _) = fixture();
    let action = photocraft_engine::actions_cmds::Action::new(
        "A",
        steps.as_array().unwrap().iter().map(|s| photocraft_engine::actions_cmds::ActionStep::new(s[0].as_str().unwrap(), s[1].clone())).collect(),
    );
    use photocraft_engine::actions_cmds::ActionsExt;
    native.actions_mut().list.push(action).unwrap();
    let ran = native.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(ran.get("failed").is_none(), "{ran}");

    let (mut loaded, _) = fixture();
    let r = loaded.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    assert_eq!(r["unsupported"], json!([]), "{r}");
    let loaded_steps = loaded.execute("actions.get", json!({"action": "A"})).unwrap()["steps"].clone();
    let ran = loaded.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(ran.get("failed").is_none(), "{ran}");
    (native, loaded, loaded_steps)
}

/// Each layer's place, blending and effects match, and its pixels within `tolerance`.
fn same_result(a: &Session, b: &Session, tolerance: f32) {
    let (a, b) = (&a.active().unwrap().doc, &b.active().unwrap().doc);
    assert_eq!(a.layers.len(), b.layers.len());
    for (x, y) in a.layers.iter().zip(&b.layers) {
        assert_eq!((&x.name, x.blend, x.opacity, x.fill_opacity), (&y.name, y.blend, y.opacity, y.fill_opacity));
        assert_eq!(x.effects.items.len(), y.effects.items.len(), "{:?} / {:?}", x.effects, y.effects);
        let (sx, sy) = (x.surface().unwrap(), y.surface().unwrap());
        assert_eq!(sx.content_bounds(), sy.content_bounds());
        let bounds = sx.content_bounds();
        let worst = sx.read_region(bounds).iter().zip(sy.read_region(bounds)).map(|(p, q)| (p - q).abs()).fold(0.0f32, f32::max);
        assert!(worst <= tolerance, "layer {} differs by {worst}", x.name);
    }
    let whole = photocraft_geom::Rect::new(0, 0, 400, 300);
    let (ca, cb) = (photocraft_compose::render(a, whole), photocraft_compose::render(b, whole));
    let worst = ca.px.iter().flatten().zip(cb.px.iter().flatten()).map(|(p, q)| (p - q).abs()).fold(0.0f32, f32::max);
    assert!(worst <= tolerance, "composites differ by {worst}");
}

const RECT: [f64; 4] = [100.0, 80.0, 300.0, 200.0];

/// Ctrl+T, -15 in the options bar's rotation, commit: the box's step saves as a Transform and
/// plays back turned the same (#17071: Save Actions left it out).
#[test]
fn a_free_transform_box_step_saves_loads_and_plays_the_same() {
    let mut recorded = record(&[(
        "edit.transform",
        |layer| json!({"layer": layer.0, "rect": RECT, "quad": turned(RECT, -15.0, [1.0, 1.0], [0.0, 0.0]), "interpolation": "bicubic"}),
    )]);
    let (native, loaded, steps) = save_load_play(&mut recorded);
    assert_eq!(steps[0][0], "edit.transform");
    assert!((steps[0][1]["rotate"].as_f64().unwrap() + 15.0).abs() < 1e-9, "{steps}");
    same_result(&native, &loaded, 2.0 / 255.0);
}

/// A box scaled unevenly, turned, flipped and moved saves too, as the relative form.
#[test]
fn a_scaled_flipped_and_moved_box_saves_as_the_relative_form() {
    let mut recorded = record(&[(
        "edit.transform",
        |layer| json!({"layer": layer.0, "rect": RECT, "quad": turned(RECT, 30.0, [-0.5, 1.25], [12.0, -7.5]), "interpolation": "bilinear"}),
    )]);
    let (native, loaded, steps) = save_load_play(&mut recorded);
    let p = &steps[0][1];
    let near = |k: &str, v: f64| (p[k].as_f64().unwrap() - v).abs() < 1e-6;
    // A horizontal flip is a half turn with the height flipped.
    assert!(near("dx", 12.0) && near("dy", -7.5) && near("scaleX", 50.0) && near("scaleY", -125.0) && near("rotate", -150.0), "{p}");
    same_result(&native, &loaded, 2.0 / 255.0);
}

/// fx › Drop Shadow…, OK: the dialog's one step saves as a Set of the layer's effects and plays
/// back the same shadow (#17071: Save Actions left it out).
#[test]
fn a_layer_style_dialog_step_saves_loads_and_plays_the_same() {
    let mut recorded = record(&[("layer.layerStyle.replace", |layer| layer_style_ok(layer, json!({})))]);
    let (native, loaded, steps) = save_load_play(&mut recorded);
    // The Blending Options it carries load as their own steps, before the effects.
    let ids: Vec<&str> = steps.as_array().unwrap().iter().map(|s| s[0].as_str().unwrap()).collect();
    assert_eq!(ids, ["layer.layerStyle.blendingOptions", "layer.setProps", "layer.layerStyle.replace"], "{steps}");
    same_result(&native, &loaded, 2.0 / 255.0);
    let shadow = |s: &Session| s.active().unwrap().doc.layers.last().unwrap().effects.items.clone();
    assert_eq!(shadow(&native).len(), 1);
    assert_eq!(shadow(&native), shadow(&loaded));
}

/// Changed opacity, fill, mode and Advanced checkboxes on the Blending Options page go first as
/// a Set of the layer, then the effects.
#[test]
fn changed_blending_options_save_with_the_layer_style_step() {
    let mut recorded = record(&[("layer.layerStyle.replace", |layer| {
        layer_style_ok(layer, json!({"opacity": 60.0, "fillOpacity": 40.0, "blend": "Multiply", "transparencyShapesLayer": false}))
    })]);
    let (native, loaded, steps) = save_load_play(&mut recorded);
    let ids: Vec<&str> = steps.as_array().unwrap().iter().map(|s| s[0].as_str().unwrap()).collect();
    assert_eq!(ids.last(), Some(&"layer.layerStyle.replace"), "{steps}");
    let layer = |s: &Session| {
        let l = s.active().unwrap().doc.layers.last().unwrap().clone();
        (l.opacity, l.fill_opacity, l.blend, l.advanced.transparency_shapes)
    };
    assert_eq!(layer(&loaded), layer(&native));
    same_result(&native, &loaded, 2.0 / 255.0);
}

/// The dialog's OK sets every Blending Options value it carries. Recorded at a new layer's
/// values and played on a layer at 60 % opacity, 50 % fill, Multiply and Transparency Shapes
/// Layer off, the step resets them all, and so does the step saved and loaded back.
#[test]
fn blending_options_at_a_new_layers_values_reset_the_layer_after_a_round_trip() {
    let mut recorded = record(&[("layer.layerStyle.replace", |layer| layer_style_ok(layer, json!({})))]);
    let saved = recorded.execute("actions.save", json!({"action": "A"})).unwrap();
    assert_eq!(saved["skipped"], json!([]), "{saved}");
    let steps = recorded.execute("actions.get", json!({"action": "A"})).unwrap()["steps"].clone();
    let changed = || {
        let (mut s, layer) = fixture();
        s.execute("layer.setProps", json!({"layer": layer.0, "opacity": 0.6, "fill": 0.5, "blend": "Multiply"})).unwrap();
        s.execute("layer.layerStyle.blendingOptions", json!({"layer": layer.0, "transparencyShapesLayer": false})).unwrap();
        s
    };
    let mut native = changed();
    let action = photocraft_engine::actions_cmds::Action::new(
        "A",
        steps.as_array().unwrap().iter().map(|s| photocraft_engine::actions_cmds::ActionStep::new(s[0].as_str().unwrap(), s[1].clone())).collect(),
    );
    use photocraft_engine::actions_cmds::ActionsExt;
    native.actions_mut().list.push(action).unwrap();
    native.execute("actions.play", json!({"action": "A"})).unwrap();
    let mut loaded = changed();
    let r = loaded.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    assert_eq!(r["unsupported"], json!([]), "{r}");
    loaded.execute("actions.play", json!({"action": "A"})).unwrap();
    let layer = |s: &Session| {
        let l = s.active().unwrap().doc.layers.last().unwrap().clone();
        (l.opacity, l.fill_opacity, l.blend, l.advanced.transparency_shapes)
    };
    assert_eq!(layer(&native), (1.0, 1.0, photocraft_color::BlendMode::Normal, true));
    assert_eq!(layer(&loaded), layer(&native));
    same_result(&native, &loaded, 2.0 / 255.0);
}

/// The box and the dialog recorded together, as the issue did, save every step: the file is not
/// an empty action.
#[test]
fn the_reported_recording_saves_every_step() {
    let mut recorded = record(&[
        ("edit.transform", |layer| json!({"layer": layer.0, "rect": RECT, "quad": turned(RECT, -15.0, [1.0, 1.0], [0.0, 0.0]), "interpolation": "bicubic"})),
        ("layer.layerStyle.replace", |layer| layer_style_ok(layer, json!({}))),
    ]);
    let (native, loaded, steps) = save_load_play(&mut recorded);
    assert_eq!(steps.as_array().unwrap().len(), 4, "{steps}");
    same_result(&native, &loaded, 2.0 / 255.0);
}

/// What the file can't hold still refuses without `skipUnsupported`, and is listed with it: a
/// distorted box, a skewed one, a knockout the Set has no key for, a changed global light.
#[test]
fn steps_the_file_cannot_hold_are_still_refused() {
    let skew = json!([[100.0, 80.0], [300.0, 80.0], [340.0, 200.0], [140.0, 200.0]]);
    let distort = json!([[100.0, 80.0], [300.0, 90.0], [310.0, 200.0], [100.0, 200.0]]);
    let mut light = layer_style_ok(LayerId(2), json!({}));
    light["globalLight"] = json!({"angle": 45});
    let cases = [
        ("edit.transform", json!({"rect": RECT, "quad": skew})),
        ("edit.transform", json!({"rect": RECT, "quad": distort})),
        ("edit.transform", json!({"quad": turned(RECT, 10.0, [1.0, 1.0], [0.0, 0.0])})),
        ("edit.transform", json!({"layers": [2, 3], "rect": RECT, "quad": turned(RECT, 10.0, [1.0, 1.0], [0.0, 0.0])})),
        ("edit.transform", json!({"matrix": [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]})),
        ("layer.layerStyle.replace", layer_style_ok(LayerId(2), json!({"knockout": "deep"}))),
        ("layer.layerStyle.replace", light),
        // A named layer's Set loads without the Advanced checkboxes.
        ("layer.layerStyle.replace", {
            let mut p = layer_style_ok(LayerId(2), json!({"transparencyShapesLayer": false}));
            p["layer"] = json!("Shape");
            p
        }),
    ];
    for (id, params) in cases {
        let a = photocraft_engine::actions_cmds::Action::new("A", vec![photocraft_engine::actions_cmds::ActionStep::new(id, params.clone())]);
        assert!(photocraft_engine::atn_cmds::export("S", &[&a], &[], false).is_err(), "{id} {params}");
        let (_, skipped) = photocraft_engine::atn_cmds::export("S", &[&a], &[], true).unwrap();
        assert_eq!(skipped.len(), 1, "{id} {params}");
    }
    // A plain move needs no frame.
    let a = photocraft_engine::actions_cmds::Action::new(
        "A",
        vec![photocraft_engine::actions_cmds::ActionStep::new("edit.transform", json!({"matrix": [1.0, 0.0, 0.0, 1.0, 4.5, -2.0]}))],
    );
    assert!(photocraft_engine::atn_cmds::export("S", &[&a], &[], false).is_ok());
    // The same wide box drawn exactly into 100 × 100 is a scale.
    let a = photocraft_engine::actions_cmds::Action::new(
        "A",
        vec![photocraft_engine::actions_cmds::ActionStep::new(
            "edit.transform",
            json!({"rect": [0.0, 0.0, 1.0e6, 100.0], "quad": [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]]}),
        )],
    );
    assert!(photocraft_engine::atn_cmds::export("S", &[&a], &[], false).is_ok());
}

/// #17071 review: a Blend If entry that isn't a range pair, and a box 10⁶ px wide drawn into 100 px
/// with its bottom right off by a pixel (a distortion) are refused too.
#[test]
fn malformed_blend_if_and_a_small_distortion_are_refused() {
    let cases = [
        ("layer.layerStyle.replace", layer_style_ok(LayerId(2), json!({"blendIf": ["x"]}))),
        ("edit.transform", json!({"rect": [0.0, 0.0, 1.0e6, 100.0], "quad": [[0.0, 0.0], [100.0, 0.0], [101.0, 100.0], [0.0, 100.0]]})),
    ];
    let exported: Vec<String> = cases
        .iter()
        .filter(|(id, params)| {
            let a = photocraft_engine::actions_cmds::Action::new("A", vec![photocraft_engine::actions_cmds::ActionStep::new(*id, params.clone())]);
            photocraft_engine::atn_cmds::export("S", &[&a], &[], false).is_ok()
        })
        .map(|(id, params)| format!("{id} {params}"))
        .collect();
    assert!(exported.is_empty(), "saved, should be refused: {exported:#?}");
}

/// #17071 review: an empty `channels` list turns no channel off, as `[true, true, true]` doesn't
/// (`layer.layerStyle.blendingOptions` excludes only the channels listed as false), so the step
/// saves and plays back the same.
#[test]
fn a_layer_style_step_with_no_channels_listed_saves_and_plays_the_same() {
    let mut recorded = record(&[("layer.layerStyle.replace", |layer| layer_style_ok(layer, json!({"channels": []})))]);
    let (native, loaded, _) = save_load_play(&mut recorded);
    same_result(&native, &loaded, 2.0 / 255.0);
}

/// A loaded Set of a layer's effects saves back as it was recorded, settings the effects reader
/// doesn't model included, until the step's effects are edited.
#[test]
fn a_loaded_layer_style_set_saves_back_unchanged() {
    use craft_psd::atn;
    use craft_psd::descriptor::Value as D;
    use photocraft_engine::actions_cmds::{Action, ActionStep};
    use photocraft_engine::atn_cmds::{export, import};
    let step = layer_style_ok(LayerId(2), json!({}));
    let mut step = step.as_object().unwrap().clone();
    // The effects alone, as a loaded Photoshop step has them.
    step.remove("layer");
    step.remove("blendingOptions");
    let (bytes, _) = export("S", &[&Action::new("A", vec![ActionStep::new("layer.layerStyle.replace", Value::Object(step))])], &[], false).unwrap();
    // As Photoshop would write it, with a setting PhotoCraft has no field for.
    let mut file = atn::parse(&bytes).unwrap();
    let item = &mut file.actions[0].items[0];
    let Some(D::Descriptor(fx)) = item.descriptor.as_mut().unwrap().items.iter_mut().find(|(k, _)| k.is("T   ")).map(|(_, v)| v) else { panic!() };
    let Some(D::Descriptor(shadow)) = fx.items.iter_mut().find(|(k, _)| k.is("DrSh")).map(|(_, v)| v) else { panic!() };
    shadow.items.push((craft_psd::descriptor::Id::new("futureSetting"), D::Boolean(true)));
    let recorded = atn::write(&file).unwrap();

    let loaded = import(&recorded).unwrap();
    assert!(loaded.unsupported.is_empty());
    let action = &loaded.actions[0];
    assert_eq!(action.steps[0].command, "layer.layerStyle.replace");
    let (saved, _) = export("S", &[action], &[], false).unwrap();
    assert_eq!(atn::parse(&saved).unwrap().actions[0].items[0].descriptor, file.actions[0].items[0].descriptor);
    // The loaded step plays.
    let (mut s, _) = fixture();
    s.execute(&action.steps[0].command, action.steps[0].params.clone()).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.last().unwrap().effects.items.len(), 1);

    // Edited, it saves what it now plays.
    let mut edited = action.clone();
    edited.steps[0].params["effects"][0]["params"] = json!({"opacity": 80});
    let (saved, _) = export("S", &[&edited], &[], false).unwrap();
    let again = import(&saved).unwrap();
    assert_ne!(atn::parse(&saved).unwrap().actions[0].items[0].descriptor, file.actions[0].items[0].descriptor);
    let (mut s, _) = fixture();
    s.execute(&again.actions[0].steps[0].command, again.actions[0].steps[0].params.clone()).unwrap();
    let Some(photocraft_doc::Effect::DropShadow(shadow)) = s.active().unwrap().doc.layers.last().unwrap().effects.items.first().cloned() else { panic!() };
    let o = shadow.common.opacity;
    assert!((o - 0.8).abs() < 1e-3, "{o}");
}

/// A Set that scales the effects or turns them off loads as a kept step: the replayed step
/// would draw them at their own size, on the layer's own switch.
#[test]
fn a_scaled_or_switched_off_layer_style_set_stays_a_kept_step() {
    use craft_psd::atn;
    use craft_psd::descriptor::Value as D;
    use photocraft_engine::actions_cmds::{Action, ActionStep};
    use photocraft_engine::atn_cmds::{export, import};
    let mut step = layer_style_ok(LayerId(2), json!({}));
    step.as_object_mut().unwrap().remove("layer");
    step.as_object_mut().unwrap().remove("blendingOptions");
    let (bytes, _) = export("S", &[&Action::new("A", vec![ActionStep::new("layer.layerStyle.replace", step)])], &[], false).unwrap();
    for (key, value) in [("Scl ", D::UnitFloat { unit: *b"#Prc", value: 200.0 }), ("masterFXSwitch", D::Boolean(false))] {
        let mut file = atn::parse(&bytes).unwrap();
        let item = &mut file.actions[0].items[0];
        let Some(D::Descriptor(fx)) = item.descriptor.as_mut().unwrap().items.iter_mut().find(|(k, _)| k.is("T   ")).map(|(_, v)| v) else { panic!() };
        fx.items.iter_mut().find(|(k, _)| k.is(key)).unwrap().1 = value;
        let loaded = import(&atn::write(&file).unwrap()).unwrap();
        assert_eq!(loaded.unsupported.len(), 1, "{key}");
    }
}

/// A Layer Style step with changed Blending Options saves as two items, a Set of the layer and
/// the Set of its effects; with the step's dialog on, only the effects item shows it, so playback
/// stops once for the one recorded step.
#[test]
fn a_layer_style_step_with_its_dialog_on_stops_once() {
    let mut recorded = record(&[("layer.layerStyle.replace", |layer| layer_style_ok(layer, json!({"opacity": 60.0})))]);
    recorded.execute("actions.dialog", json!({"action": "A", "step": 0, "enabled": true})).unwrap();
    let saved = recorded.execute("actions.save", json!({"action": "A"})).unwrap();
    let (mut loaded, _) = fixture();
    loaded.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    let action = loaded.execute("actions.get", json!({"action": "A"})).unwrap();
    let ids: Vec<&str> = action["steps"].as_array().unwrap().iter().map(|s| s[0].as_str().unwrap()).collect();
    assert_eq!(ids.len(), 3, "{action}");
    assert_eq!(action["dialogs"], json!([2]), "{action}");
}

/// Ctrl+T over a selection wider than the layer's pixels: the box is the selection's bounds, and
/// the saved Transform scales about the same centre when it plays back.
#[test]
fn a_box_over_a_padded_selection_plays_back_about_the_same_centre() {
    const SELECTION: [f64; 4] = [0.0, 0.0, 300.0, 220.0];
    let mut recorded = record(&[
        ("select.rect", |_| json!({"x": 0, "y": 0, "width": 300, "height": 220})),
        (
            "edit.transform",
            |layer| json!({"layer": layer.0, "rect": SELECTION, "quad": turned(SELECTION, 0.0, [1.5, 1.5], [0.0, 0.0]), "interpolation": "bilinear"}),
        ),
    ]);
    let (native, loaded, _) = save_load_play(&mut recorded);
    same_result(&native, &loaded, 2.0 / 255.0);
}

/// A Layer Style step the effects descriptor can't hold whole refuses: two Outer Glows, which
/// have no list key, would save as one.
#[test]
fn a_layer_style_step_with_two_outer_glows_is_refused() {
    let mut step = layer_style_ok(LayerId(2), json!({}));
    step["effects"] = json!([{"kind": "outerGlow", "params": {"size": 5}}, {"kind": "outerGlow", "params": {"size": 20}}]);
    let a = photocraft_engine::actions_cmds::Action::new("A", vec![photocraft_engine::actions_cmds::ActionStep::new("layer.layerStyle.replace", step.clone())]);
    assert!(photocraft_engine::atn_cmds::export("S", &[&a], &[], false).is_err());
    // One glow still saves.
    step["effects"] = json!([{"kind": "outerGlow", "params": {"size": 5}}]);
    let a = photocraft_engine::actions_cmds::Action::new("A", vec![photocraft_engine::actions_cmds::ActionStep::new("layer.layerStyle.replace", step)]);
    assert!(photocraft_engine::atn_cmds::export("S", &[&a], &[], false).is_ok());
}

/// The saved Set of a drop shadow's effects, as a `.atn` file to edit before loading.
fn saved_shadow_set() -> craft_psd::atn::AtnFile {
    use photocraft_engine::actions_cmds::{Action, ActionStep};
    let mut step = layer_style_ok(LayerId(2), json!({}));
    step.as_object_mut().unwrap().remove("layer");
    step.as_object_mut().unwrap().remove("blendingOptions");
    let (bytes, _) =
        photocraft_engine::atn_cmds::export("S", &[&Action::new("A", vec![ActionStep::new("layer.layerStyle.replace", step)])], &[], false).unwrap();
    craft_psd::atn::parse(&bytes).unwrap()
}

/// The effects descriptor (`T   `) of the first item of `file`.
fn effects_of(file: &mut craft_psd::atn::AtnFile) -> &mut craft_psd::descriptor::Descriptor {
    use craft_psd::descriptor::Value as D;
    let item = &mut file.actions[0].items[0];
    let Some(D::Descriptor(fx)) = item.descriptor.as_mut().unwrap().items.iter_mut().find(|(k, _)| k.is("T   ")).map(|(_, v)| v) else { panic!() };
    fx
}

/// How many steps of `file` load as kept Photoshop steps.
fn unsupported_after_load(file: &craft_psd::atn::AtnFile) -> usize {
    photocraft_engine::atn_cmds::import(&craft_psd::atn::write(file).unwrap()).unwrap().unsupported.len()
}

/// A Set of the effects of something that isn't a layer (here the target channel) loads as a
/// kept step, not as a Set of the active layer's effects.
#[test]
fn a_set_of_effects_on_a_channel_reference_stays_a_kept_step() {
    use craft_psd::descriptor::{Id, ReferenceItem, Value as D};
    let mut file = saved_shadow_set();
    assert_eq!(unsupported_after_load(&file), 0);
    let descriptor = file.actions[0].items[0].descriptor.as_mut().unwrap();
    let Some(D::Reference(r)) = descriptor.items.iter_mut().find(|(k, _)| k.is("null")).map(|(_, v)| v) else { panic!() };
    let Some(ReferenceItem::Enumerated { class, value, .. }) = r.last_mut() else { panic!("{r:?}") };
    assert!(value.is("Trgt"));
    class.class_id = Id::new("Chnl");
    assert_eq!(unsupported_after_load(&file), 1);
}

/// An effect key holding something other than an effect loads as a kept step: played, it would
/// clear the layer's style.
#[test]
fn a_set_with_a_malformed_effect_stays_a_kept_step() {
    use craft_psd::descriptor::Value as D;
    let mut file = saved_shadow_set();
    effects_of(&mut file).items.iter_mut().find(|(k, _)| k.is("DrSh")).unwrap().1 = D::Boolean(true);
    assert_eq!(unsupported_after_load(&file), 1);
}

/// More effects than a Layer Style step may play load as a kept step; as many as it may play
/// still load as the step.
#[test]
fn a_set_with_more_effects_than_a_step_plays_stays_a_kept_step() {
    use craft_psd::descriptor::{Id, Value as D};
    for (count, kept) in [(256, 0), (257, 1)] {
        let mut file = saved_shadow_set();
        let fx = effects_of(&mut file);
        let at = fx.items.iter().position(|(k, _)| k.is("DrSh")).unwrap();
        let (_, shadow) = fx.items.remove(at);
        fx.items.push((Id::new("dropShadowMulti"), D::List(vec![shadow; count])));
        assert_eq!(unsupported_after_load(&file), kept, "{count}");
    }
}
