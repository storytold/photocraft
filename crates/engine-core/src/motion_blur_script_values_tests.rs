use craft::automation::actions::{Action, ActionStep};
use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::ActionsExt;

const ID: &str = "filter.blur.motionBlur";
const AREA: Rect = Rect::new(0, 0, 13, 11);

fn dot() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 13, "height": 11, "background": "black"})).unwrap();
    s.edit("White dot", |doc, id| {
        doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap().write_pixel(6, 5, &[1.0; 4]);
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(AREA)
}

fn run(p: Value) -> (Value, Vec<f32>) {
    let mut s = dot();
    // Bound the output even for a 2000 px kernel.
    s.execute("select.all", json!({})).unwrap();
    let reply = s.execute(ID, p).unwrap();
    (reply["filter"].clone(), pixels(&s))
}

#[test]
fn scripted_motion_blur_reports_and_draws_the_limited_angle_and_rounded_distance() {
    for sign in [1, -1] {
        let expected = run(json!({"angle": sign * 90}));
        assert_eq!(expected.0["angle"].as_f64(), Some(f64::from(sign * 90)));
        for angle in [91, 100, 135, 179, 180, 181, 200, 270, 360, 400] {
            assert_eq!(run(json!({"angle": sign * angle})), expected, "angle {}", sign * angle);
        }
    }
    for (given, used) in [(0.0, 1), (-3.0, 1), (2001.0, 2000), (2.4, 2), (2.6, 3), (3.5, 4)] {
        let actual = run(json!({"distance": given}));
        assert_eq!(actual.0["distance"].as_f64(), Some(f64::from(used)));
        assert_eq!(actual, run(json!({"distance": used})), "distance {given}");
    }
    assert_ne!(run(json!({"distance": 2})).1, run(json!({"distance": 3})).1);
    assert_eq!(run(json!({"angle": 12.5})).0["angle"], 12.5);
}

#[test]
fn new_motion_blur_smart_filters_and_recordings_keep_the_values_used() {
    let mut s = dot();
    s.execute("actions.record", json!({"name": "Blur"})).unwrap();
    let params = json!({"angle": 135, "distance": 7.5});
    s.execute(ID, params.clone()).unwrap();
    let blurred = pixels(&s);
    s.execute("actions.stop", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let play = s.execute("actions.play", json!({"action": "Blur"})).unwrap();
    assert_eq!(play["ran"], 1, "{play}");
    assert_eq!(pixels(&s), blurred);

    let mut s = dot();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(ID, params).unwrap();
    let st = s.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("expected smart object") };
    let stored = &sm.smart_filters[0].params;
    assert_eq!(stored["angle"].as_f64(), Some(90.0));
    assert_eq!(stored["distance"].as_f64(), Some(8.0));
}

#[test]
fn an_older_action_and_stored_motion_blur_keep_their_original_direction() {
    let mut s = dot();
    let params = json!({"angle": 135, "distance": 7.5});
    let st = s.active().unwrap();
    let src = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let stored = crate::filters::apply_filter_to_surface(ID, &params, src, AREA, None, AREA).unwrap().unwrap().read_region(AREA);
    assert_ne!(stored, run(params.clone()).1);
    s.actions_mut().list.push(Action::new("Older", vec![ActionStep::new(ID, params)])).unwrap();
    let play = s.execute("actions.play", json!({"action": "Older"})).unwrap();
    assert_eq!(play["ran"], 1, "{play}");
    assert_eq!(pixels(&s), stored);
}
