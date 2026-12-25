use serde_json::{Value, json};

use crate::Session;

const LONG: &str = "Bartholomew Featherstonehaugh";
const HEADLINE: &str = "Summer concerts in the harbour";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 900, "height": 480, "resolution": 72})).unwrap();
    s
}

fn width(result: &Value) -> i64 {
    result["bounds"][2].as_i64().unwrap() - result["bounds"][0].as_i64().unwrap()
}

fn sizes(s: &mut Session) -> Vec<f64> {
    let info = s.execute("type.info", json!({})).unwrap();
    info["runs"].as_array().unwrap().iter().map(|r| r["style"]["size_pt"].as_f64().unwrap()).collect()
}

fn undo_steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn a_long_line_fills_the_width_and_a_short_one_stays_at_the_largest_size() {
    let mut s = session();
    for align in ["left", "center", "right"] {
        let steps = undo_steps(&s);
        let long = s.execute("type.create", json!({"text": LONG, "x": 450, "y": 200, "align": align, "fitWidth": 520, "maxSize": 64})).unwrap();
        assert_eq!(undo_steps(&s), steps + 1);
        assert!((515..=520).contains(&width(&long)), "{long}");
        assert_eq!(long["fit"]["width"], width(&long));
        assert_eq!(long["fit"]["fits"], true);
        let size = long["fit"]["size"].as_f64().unwrap();
        assert!(size < 64.0 && sizes(&mut s).iter().all(|got| (got - size).abs() < 1e-3), "{long}");
        // The text hangs from its anchor by its alignment and nothing is scaled.
        let info = s.execute("type.info", json!({})).unwrap();
        assert_eq!(info["transform"], json!([1.0, 0.0, 0.0, 1.0, 450.0, 200.0]));
        let (left, right) = (450 - long["bounds"][0].as_i64().unwrap(), long["bounds"][2].as_i64().unwrap() - 450);
        match align {
            "left" => assert!(left.abs() < 10, "{long}"),
            "right" => assert!(right.abs() < 10, "{long}"),
            _ => assert!((left - right).abs() < 10, "{long}"),
        }

        let short = s.execute("type.create", json!({"text": "Ada", "x": 450, "y": 200, "align": align, "fitWidth": 520, "maxSize": 64})).unwrap();
        assert_eq!(short["fit"]["size"], 64.0);
        assert!(width(&short) < 520);
    }
}

/// Mixed sizes become one, the layer's own transform counts, and the step can be undone.
#[test]
fn set_style_fits_an_existing_layer_in_one_step() {
    let mut s = session();
    s.execute("type.create", json!({"text": LONG, "x": 40, "y": 200, "size": 20})).unwrap();
    s.execute("type.setStyle", json!({"range": [0, 5], "size": 40})).unwrap();
    s.execute("edit.transform", json!({"scaleX": 200, "scaleY": 200})).unwrap();
    let before = s.execute("type.info", json!({})).unwrap();
    let steps = undo_steps(&s);
    let fitted = s.execute("type.setStyle", json!({"fitWidth": 520, "color": "#ff0000"})).unwrap();
    assert_eq!(undo_steps(&s), steps + 1);
    assert!((515..=520).contains(&width(&fitted)), "{fitted}");
    assert_eq!(fitted["transform"], before["transform"]);
    assert_eq!(fitted["runs"].as_array().unwrap().len(), 1, "{fitted}");
    // The same fit, with its limit and its answer in the points the scaled layer shows.
    let size = fitted["fit"]["size"].as_f64().unwrap();
    let shown = s.execute("type.setStyle", json!({"fitWidth": 520, "metricsAsShown": true, "maxSize": size * 1.5})).unwrap();
    assert!((shown["fit"]["size"].as_f64().unwrap() - size * 1.5).abs() < 0.01, "{shown}");
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.execute("type.info", json!({})).unwrap()["runs"], before["runs"]);
}

/// Coloured text too: pixels at its edge that are too faint to draw do not count as width.
#[test]
fn coloured_text_is_within_the_width_at_every_depth() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 900, "height": 480, "depth": depth})).unwrap();
        for wanted in [203, 520] {
            let made = s.execute("type.create", json!({"text": LONG, "x": 40.3, "y": 200, "color": "#ff8040", "fitWidth": wanted})).unwrap();
            assert!((wanted - 3..=wanted).contains(&width(&made)), "{depth} bit: {made}");
        }
    }
}

#[test]
fn text_too_wide_at_the_smallest_size_says_so() {
    let mut s = session();
    let made = s.execute("type.create", json!({"text": LONG, "name": "Badge", "x": 40, "y": 200, "fitWidth": 200, "maxSize": 64, "minSize": 40})).unwrap();
    assert_eq!((&made["fit"]["size"], &made["fit"]["fits"]), (&json!(40.0), &json!(false)));
    let warning = made["warnings"][0].as_str().unwrap();
    assert!(warning.contains("\"Badge\"") && warning.contains(&format!("{} px", width(&made))), "{warning}");
}

/// The size in a box is the largest: every line fits and no word is broken, and a little larger one or the other fails.
#[test]
fn paragraph_text_fills_its_box_without_breaking_a_word() {
    let mut s = session();
    let word_ends: Vec<usize> = HEADLINE.char_indices().filter(|(_, c)| *c == ' ').map(|(at, _)| at).chain([HEADLINE.len()]).collect();
    let whole = |info: &Value| {
        let lines = info["lines"].as_array().unwrap();
        // A line's end may include the space it wraps at.
        let words = lines.iter().all(|l| {
            let end = l["end"].as_u64().unwrap() as usize;
            word_ends.contains(&end) || word_ends.contains(&(end - 1))
        });
        let bottom = lines.last().map_or(0.0, |l| l["baseline"].as_f64().unwrap() + l["descent"].as_f64().unwrap());
        (info.get("textCut").is_none() && words, bottom)
    };
    // One box the height limits, one the longest word limits.
    for (w, h) in [(500.0, 120.0), (160.0, 440.0)] {
        let made = s.execute("type.create", json!({"text": HEADLINE, "box": [20, 20, w, h], "fitBox": true})).unwrap();
        assert_eq!(made["fit"]["fits"], true, "{made}");
        assert!(made.get("textCut").is_none() && made.get("warnings").is_none(), "{made}");
        let (fits, bottom) = whole(&s.execute("type.info", json!({})).unwrap());
        assert!(fits && bottom <= h + 0.1, "{made}");
        let size = made["fit"]["size"].as_f64().unwrap();
        let (fits, bottom) = whole(&s.execute("type.setStyle", json!({"size": size + 0.5})).unwrap());
        assert!(!fits || bottom > h, "{w}x{h}: {size} is not the largest");
        // The same answer for a layer that is there already.
        assert_eq!(s.execute("type.setStyle", json!({"fitBox": true})).unwrap()["fit"], made["fit"]);
    }
}

#[test]
fn a_box_too_small_at_the_smallest_size_says_so_beside_the_cut_text() {
    let mut s = session();
    let made = s.execute("type.create", json!({"text": HEADLINE, "box": [20, 20, 200, 30], "fitBox": true, "minSize": 30})).unwrap();
    assert_eq!((&made["fit"]["size"], &made["fit"]["fits"]), (&json!(30.0), &json!(false)));
    assert!(made["textCut"]["drawn"].as_u64().unwrap() < HEADLINE.len() as u64);
    assert_eq!(made["warnings"].as_array().unwrap().len(), 2, "{made}");
    // All the text is drawn, but a word had to break: only the fit can say that.
    let broken = s.execute("type.create", json!({"text": "Featherstonehaugh", "box": [20, 20, 60, 400], "fitBox": true, "minSize": 30})).unwrap();
    assert!(broken.get("textCut").is_none());
    assert_eq!((&broken["fit"]["fits"], broken["warnings"].as_array().unwrap().len()), (&json!(false), 1));
}

#[test]
fn requests_that_make_no_sense_change_nothing() {
    let mut s = session();
    let boxed = s.execute("type.create", json!({"text": HEADLINE, "box": [20, 20, 200, 80], "size": 12})).unwrap()["layer"].clone();
    let point = s.execute("type.create", json!({"text": HEADLINE, "x": 20, "y": 200})).unwrap()["layer"].clone();
    let steps = undo_steps(&s);
    for (command, params, reason) in [
        ("type.create", json!({"text": "A", "box": [0, 0, 90, 90], "fitWidth": 80}), "use fitBox"),
        ("type.create", json!({"text": "A", "fitBox": true}), "use fitWidth"),
        ("type.create", json!({"text": "A", "fitWidth": 80, "size": 12}), "maxSize"),
        ("type.create", json!({"text": "A", "fitWidth": 80, "maxSize": 10, "minSize": 20}), "larger than maxSize"),
        ("type.create", json!({"text": "A", "maxSize": 10}), "fitWidth or fitBox"),
        ("type.create", json!({"text": "A", "fitWidth": 0}), "at least 1 px"),
        ("type.setStyle", json!({"layer": boxed, "fitWidth": 80}), "use fitBox"),
        ("type.setStyle", json!({"layer": point, "fitWidth": 80, "range": [0, 2]}), "range"),
        ("type.setStyle", json!({"layers": [boxed, point], "fitWidth": 80}), "one layer"),
    ] {
        let error = s.execute(command, params.clone()).unwrap_err().to_string();
        assert!(error.contains(reason), "{params}: {error}");
    }
    assert_eq!(undo_steps(&s), steps);
}

/// Typing keeps the size the fit chose, so a recorded step must not fit the longer text again.
#[test]
fn typing_after_a_fit_is_a_step_of_its_own() {
    let mut s = session();
    s.execute("type.create", json!({"text": "Ada", "x": 40, "y": 200, "fitWidth": 300})).unwrap();
    s.execute("type.edit", json!({"replace": {"start": 3, "end": 3, "text": " Lovelace"}, "coalesce": "typing"})).unwrap();
    let (last, before) = (&s.journal[s.journal.len() - 1], &s.journal[s.journal.len() - 2]);
    assert_eq!((last.0.as_str(), before.0.as_str()), ("type.edit", "type.create"));
    assert_eq!(before.1["text"], "Ada");
}
