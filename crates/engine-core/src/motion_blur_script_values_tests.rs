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

/// Values an older build accepted as they are, and normalization would change.
fn older() -> Value {
    json!({"angle": 135, "distance": 7.5})
}

/// What an older build drew with [`older`] on [`dot`], unlike a new command with the same values.
fn older_pixels() -> Vec<f32> {
    let s = dot();
    let st = s.active().unwrap();
    let src = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let stored = crate::filters::apply_filter_to_surface(ID, &older(), src, AREA, None, AREA).unwrap().unwrap().read_region(AREA);
    let mut new = dot();
    new.execute(ID, older()).unwrap();
    assert_ne!(stored, pixels(&new));
    stored
}

fn add_older_action(s: &mut Session) {
    s.actions_mut().list.push(Action::new("Older", vec![ActionStep::new(ID, older())])).unwrap();
}

#[test]
fn an_older_action_and_stored_motion_blur_keep_their_original_direction() {
    let stored = older_pixels();
    let mut s = dot();
    add_older_action(&mut s);
    let play = s.execute("actions.play", json!({"action": "Older"})).unwrap();
    assert_eq!(play["ran"], 1, "{play}");
    assert_eq!(pixels(&s), stored);
    assert!(!s.recording.stored_values, "the playback hands the caller's state back");
}

#[test]
fn last_filter_repeats_an_older_step_with_its_original_values() {
    let stored = older_pixels();
    for params in [json!({}), json!({"rasterize": true})] {
        let mut s = dot();
        add_older_action(&mut s);
        s.execute("actions.play", json!({"action": "Older"})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        s.execute("filter.lastFilter", params.clone()).unwrap();
        assert_eq!(pixels(&s), stored, "{params}");
        assert!(!s.recording.stored_values);
    }
}

#[test]
fn saved_droplet_steps_keep_their_original_values_in_both_routes() {
    use crate::preset_store::PresetStoreExt;

    let stored = older_pixels();
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let input = path("dot.psd");
    crate::file_cmds::save_doc(&dot().active().unwrap().doc, &input, None).unwrap();
    // A step, and a script run by a step: the script's command is a new one.
    let script = json!({"script": format!("{ID} {}", older())});
    let mut new = dot();
    new.execute(ID, older()).unwrap();
    for (name, step, want) in [("step", json!([ID, older()]), &stored), ("script", json!(["file.scripts.browse", script]), &pixels(&new))] {
        for destination in ["folder", "none"] {
            let droplet = crate::session()
                .execute(
                    "file.automate.createDroplet",
                    json!({"path": path(&format!("{name}-{destination}")), "steps": [step], "destination": destination, "shim": false}),
                )
                .unwrap()["path"]
                .clone();
            let mut s = crate::session();
            s.attach_preset_store(crate::preset_store::open(Box::new(crate::preset_store::MemBackend::default())));
            let mut call = json!({"droplet": droplet, "input": [input]});
            if destination == "folder" {
                call["output"] = json!(path(&format!("out-{name}")));
            }
            let reply = s.execute("file.automate.runDroplet", call).unwrap();
            assert_eq!(reply["errors"], json!([]), "{name} {destination}: {reply}");
            if destination == "folder" {
                let written = reply["files"][0].as_str().unwrap();
                crate::file_cmds::open_bytes_as(&mut s, "out.psd", &std::fs::read(written).unwrap(), None, Some(written.to_string())).unwrap();
            }
            assert_eq!(&pixels(&s), want, "{name} {destination}");
            assert!(!s.recording.stored_values);
        }
    }
}

#[test]
fn record_again_stores_the_values_it_applied() {
    let mut s = dot();
    s.actions_mut().list.push(Action::new("Blur", vec![ActionStep::new(ID, json!({"angle": 0, "distance": 3}))])).unwrap();
    s.execute("actions.recordAgain", json!({"action": "Blur", "step": 0, "params": older()})).unwrap();
    let applied = pixels(&s);
    let step = &s.actions().list.actions()[0].steps[0].params;
    assert_eq!((step["angle"].as_f64(), step["distance"].as_f64()), (Some(90.0), Some(8.0)), "{step}");
    s.execute("edit.undo", json!({})).unwrap();
    let play = s.execute("actions.play", json!({"action": "Blur"})).unwrap();
    assert_eq!(play["ran"], 1, "{play}");
    assert_eq!(pixels(&s), applied);
}

#[test]
fn a_recorded_script_file_replays_as_it_ran_and_an_action_it_plays_stays_older() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, body: String| {
        let path = dir.path().join(name);
        std::fs::write(&path, body).unwrap();
        path.to_string_lossy().into_owned()
    };
    let direct = file("blur.txt", format!("{ID} {}", older()));
    let calls = file("calls.txt", r#"actions.play {"action": "Older"}"#.to_string());
    let stored = older_pixels();
    let mut new = dot();
    new.execute(ID, older()).unwrap();
    for (name, path, want) in [("Direct", direct, pixels(&new)), ("Calls", calls, stored)] {
        let mut s = dot();
        add_older_action(&mut s);
        s.execute("actions.record", json!({"name": name})).unwrap();
        s.execute("file.scripts.browse", json!({"path": path})).unwrap();
        assert_eq!(pixels(&s), want, "{name}: recording");
        s.execute("actions.stop", json!({})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        let play = s.execute("actions.play", json!({"action": name})).unwrap();
        assert!(play.get("failed").is_none(), "{play}");
        assert_eq!(pixels(&s), want, "{name}: playback");
    }
}
