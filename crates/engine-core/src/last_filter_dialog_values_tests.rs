//! #30820: Last Filter repeats Median and Emboss with the values their dialog was last confirmed with, also after a script ran
//! them with others.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const MEDIAN: &str = "filter.noise.median";
const EMBOSS: &str = "filter.stylize.emboss";
const LAST: &str = "filter.lastFilter";

/// Adds a document with an uneven picture, which is active then.
fn picture(s: &mut Session) {
    s.execute("file.new", json!({"width": 48, "height": 40, "background": "white"})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for i in 0..60i32 {
            let (x, y) = (i * 7 % 44, i * 11 % 36);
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
    let mut px = vec![0.0; 48 * 40 * surface.channels()];
    surface.read_region_into(doc.bounds(), &mut px);
    px
}

/// The picture after `command` with `params`, run by a script.
fn result(command: &str, params: &Value) -> Vec<f32> {
    let mut s = crate::session();
    picture(&mut s);
    s.execute(command, params.clone()).unwrap();
    pixels(&s)
}

/// OK in the dialog of `command`: it runs, then the app hands over the values.
fn confirm(s: &mut Session, command: &str, params: &Value) {
    s.execute(command, params.clone()).unwrap();
    s.note_dialog_filter(command, params.clone());
}

fn values(command: &str) -> [Value; 2] {
    if command == MEDIAN {
        [json!({"radius": 3}), json!({"radius": 1})]
    } else {
        [json!({"angle": 30, "height": 7, "amount": 250}), json!({"angle": 0, "height": 2, "amount": 100})]
    }
}

#[test]
fn a_scripted_run_does_not_replace_the_dialogs_values() {
    for command in [MEDIAN, EMBOSS] {
        let [dialog, script] = values(command);
        assert!(result(command, &dialog) != result(command, &script), "{command}: the values make a difference");
        let mut s = crate::session();
        picture(&mut s);
        confirm(&mut s, command, &dialog);
        s.execute(command, script.clone()).unwrap();
        picture(&mut s);
        let steps = s.active().unwrap().history.past_len();
        s.execute(LAST, json!({})).unwrap();
        assert!(pixels(&s) == result(command, &dialog), "{command}");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{command}");
        // The journal and so a recorded action hold what ran.
        let ran: Vec<&Value> = s.journal.iter().filter(|(id, _)| id == command).map(|(_, p)| p).collect();
        let key = if command == MEDIAN { "radius" } else { "angle" };
        assert_eq!(ran.iter().map(|p| p[key].clone()).collect::<Vec<_>>(), [&dialog, &script, &dialog].map(|p| p[key].clone()), "{command}");
    }
}

#[test]
fn without_a_dialog_run_the_last_run_is_repeated() {
    for command in [MEDIAN, EMBOSS] {
        let [first, second] = values(command);
        let mut s = crate::session();
        picture(&mut s);
        s.execute(command, first).unwrap();
        s.execute(command, second.clone()).unwrap();
        picture(&mut s);
        s.execute(LAST, json!({})).unwrap();
        assert!(pixels(&s) == result(command, &second), "{command}");
    }
}

/// The newest filter is the one repeated, and the others repeat their last run whoever ran it.
#[test]
fn other_filters_repeat_as_before() {
    let mut s = crate::session();
    picture(&mut s);
    confirm(&mut s, MEDIAN, &json!({"radius": 3}));
    let blur = "filter.blur.gaussianBlur";
    confirm(&mut s, blur, &json!({"radius": 4}));
    s.execute(blur, json!({"radius": 1})).unwrap();
    picture(&mut s);
    s.execute(LAST, json!({})).unwrap();
    assert!(pixels(&s) == result(blur, &json!({"radius": 1})));
}
