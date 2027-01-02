//! #31948: Last Filter repeats Shape Blur, Unsharp Mask, Minimum and Trace Contour with the values
//! last confirmed in their dialog, also after a script ran them with other values.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::presets::PresetsExt;

const SHAPE_BLUR: &str = "filter.blur.shapeBlur";
const UNSHARP_MASK: &str = "filter.sharpen.unsharpMask";
const MINIMUM: &str = "filter.other.minimum";
const TRACE_CONTOUR: &str = "filter.stylize.traceContour";
const LAST: &str = "filter.lastFilter";

/// Adds a document with high-contrast edges and colour patches so every tested filter changes pixels visibly.
fn picture(s: &mut Session) {
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for i in 0..80i32 {
            let (x, y) = (i * 7 % 60, i * 11 % 44);
            let v = (i % 5) as f32 / 5.0;
            surface.fill_rect(Rect::new(x, y, x + 2 + i % 4, y + 2 + i % 3), &[v, 1.0 - v, 0.5, 1.0]);
        }
        Ok(())
    })
    .unwrap();
}

fn pixels(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    let surface = doc.layers[0].surface().unwrap();
    let mut px = vec![0.0; 64 * 48 * surface.channels()];
    surface.read_region_into(doc.bounds(), &mut px);
    px
}

fn result(command: &str, params: &Value) -> Vec<f32> {
    let mut s = crate::session();
    picture(&mut s);
    s.execute(command, params.clone()).unwrap();
    pixels(&s)
}

fn confirm(s: &mut Session, command: &str, params: &Value) {
    s.begin_dialog_run(command);
    s.execute(command, params.clone()).unwrap();
    s.end_dialog_run();
}

fn cases() -> [(&'static str, &'static str, Value, Value); 4] {
    [
        (SHAPE_BLUR, "radius", json!({"radius": 12, "shape": "star"}), json!({"radius": 5, "shape": "circle"})),
        (UNSHARP_MASK, "amount", json!({"amount": 200, "radius": 3.0, "threshold": 0}), json!({"amount": 100, "radius": 2.0, "threshold": 3})),
        (MINIMUM, "radius", json!({"radius": 3, "preserve": "squareness"}), json!({"radius": 5, "preserve": "roundness"})),
        (TRACE_CONTOUR, "level", json!({"level": 100, "edge": "lower"}), json!({"level": 50, "edge": "upper"})),
    ]
}

#[test]
fn scripted_run_does_not_replace_dialog_values_for_measured_filters() {
    for (command, key, dialog, script) in cases() {
        assert!(result(command, &dialog) != result(command, &script), "{command}: dialog and script values must differ");
        let mut s = crate::session();
        picture(&mut s);
        confirm(&mut s, command, &dialog);
        s.execute(command, script.clone()).unwrap();
        picture(&mut s);
        let steps = s.active().unwrap().history.past_len();
        s.execute(LAST, json!({})).unwrap();
        assert!(pixels(&s) == result(command, &dialog), "{command}: Last Filter must repeat confirmed dialog values");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{command}");
        // The journal (and recorded actions) retain the actual parameters of each run.
        let ran: Vec<&Value> = s.journal.iter().filter(|(id, _)| id == command).map(|(_, p)| p).collect();
        assert_eq!(ran.iter().map(|p| p[key].clone()).collect::<Vec<_>>(), vec![dialog[key].clone(), script[key].clone(), dialog[key].clone()], "{command}");
        if command == SHAPE_BLUR {
            assert_eq!(ran[2]["shape"], "star", "Shape Blur must repeat the confirmed shape as well");
        }
    }
}

#[test]
fn without_a_dialog_run_the_last_scripted_run_is_repeated() {
    for (command, _, first, second) in cases() {
        let mut s = crate::session();
        picture(&mut s);
        s.execute(command, first).unwrap();
        s.execute(command, second.clone()).unwrap();
        picture(&mut s);
        s.execute(LAST, json!({})).unwrap();
        assert!(pixels(&s) == result(command, &second), "{command}");
    }
}

#[test]
fn scripted_run_of_another_filter_still_wins_and_unlisted_filters_keep_old_rule() {
    let mut s = crate::session();
    picture(&mut s);
    confirm(&mut s, UNSHARP_MASK, &json!({"amount": 200, "radius": 3.0, "threshold": 0}));
    let blur = "filter.blur.gaussianBlur";
    confirm(&mut s, blur, &json!({"radius": 4}));
    s.execute(blur, json!({"radius": 1})).unwrap();
    picture(&mut s);
    s.execute(LAST, json!({})).unwrap();
    assert!(pixels(&s) == result(blur, &json!({"radius": 1})));
}

#[test]
fn multichannel_all_inks_shape_blur_keeps_resolved_shape_path() {
    let mut s = crate::session();
    picture(&mut s);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    let shape_id = "test-shape-blur-all-inks";
    let shape_path = {
        let shape = s.presets_mut().shapes.iter_mut().flat_map(|g| &mut g.items).next().expect("at least one built-in shape");
        shape.id = Some(shape_id.into());
        crate::vector_cmds::path_json(&shape.path)
    };
    confirm(&mut s, SHAPE_BLUR, &json!({"radius": 10, "shapeId": shape_id}));
    let (id, params) = crate::filters::last_filter(&s).expect("last filter recorded");
    assert_eq!(id, SHAPE_BLUR);
    assert_eq!(params.get("shapePath"), Some(&shape_path), "expected resolved shapePath in confirmed params: {params}");
}
