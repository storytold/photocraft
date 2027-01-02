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

    // Without a fit the text still folds into the step that made the layer.
    s.execute("type.create", json!({"text": "Ada", "x": 40, "y": 300, "fitBox": false, "fitWidth": null})).unwrap();
    s.execute("type.edit", json!({"replace": {"start": 3, "end": 3, "text": " Lovelace"}, "coalesce": "typing again"})).unwrap();
    let last = &s.journal[s.journal.len() - 1];
    assert_eq!((last.0.as_str(), &last.1["text"]), ("type.create", &json!("Ada Lovelace")));
}

/// Letters or lines moved out of the box do not fit it, however small; accents and side bearings are no reason to refuse.
#[test]
fn a_box_holds_the_letters_where_they_are_drawn() {
    let mut s = session();
    let mut fits = |style: Value| {
        let mut params = json!({"text": "Ågj", "box": [20, 20, 500, 100], "fitBox": true, "maxSize": 12, "minSize": 12});
        params.as_object_mut().unwrap().extend(style.as_object().unwrap().clone());
        s.execute("type.create", params).unwrap()["fit"]["fits"].clone()
    };
    for style in [
        json!({"baselineShift": -200}),
        json!({"baselineShift": 200}),
        json!({"verticalScale": 1000}),
        json!({"startIndent": -1000}),
        json!({"startIndent": 1000}),
        json!({"orientation": "vertical", "startIndent": -1000, "color": [0, 0, 0, 0]}),
    ] {
        assert_eq!(fits(style.clone()), false, "{style}");
    }
    for style in [json!({}), json!({"italic": true, "align": "right"}), json!({"orientation": "vertical"}), json!({"align": "justifyAll"})] {
        assert_eq!(fits(style.clone()), true, "{style}");
    }
}

/// Two points of shift lift a tiny letter out of the box, but not a large one.
#[test]
fn a_size_that_fits_is_found_when_the_smallest_does_not() {
    let mut s = session();
    let lifted = s.execute("type.create", json!({"text": "A", "box": [20, 20, 500, 100], "fitBox": true, "baselineShift": 2})).unwrap();
    let plain = s.execute("type.create", json!({"text": "A", "box": [20, 20, 500, 100], "fitBox": true})).unwrap();
    assert_eq!(lifted["fit"], plain["fit"]);
    assert_eq!(lifted["fit"]["fits"], true);
    // Limits closer together than the sizes tried: 12.01 pt would fit, but is above the largest allowed. Only
    // the letter stands out, so the lines keep the largest size.
    let narrow = json!({"text": "A", "box": [20, 20, 500, 100], "fitBox": true, "baselineShift": 4.2028, "minSize": 12.001, "maxSize": 12.006});
    assert_eq!(s.execute("type.create", narrow).unwrap()["fit"], json!({"size": 12.006, "fits": false}));
}

#[test]
fn a_box_holds_warped_letters() {
    let mut s = session();
    let plain = s.execute("type.create", json!({"text": HEADLINE, "box": [20, 20, 500, 120], "fitBox": true})).unwrap();
    s.execute("type.warpText", json!({"style": "arcLower", "bend": 60})).unwrap();
    let warped = s.execute("type.setStyle", json!({"fitBox": true})).unwrap();
    assert_eq!(warped["fit"]["fits"], true, "{warped}");
    assert!(warped["bounds"][3].as_i64().unwrap() <= 140, "{warped}");
    assert!(warped["fit"]["size"].as_f64() < plain["fit"]["size"].as_f64(), "{warped}");
}

#[test]
fn transparent_text_has_no_width_to_fit() {
    let mut s = session();
    // The second is too faint to draw at 8 bit.
    for alpha in [0.0, 0.001] {
        let made = s.execute("type.create", json!({"text": LONG, "x": 20, "y": 200, "color": [1, 0, 0, alpha], "fitWidth": 5, "maxSize": 40})).unwrap();
        assert_eq!(made["fit"], json!({"size": 40.0, "width": 0, "fits": true}));
    }
}

/// A float colour can be bright enough to show through almost no alpha.
#[test]
fn bright_float_text_with_very_little_alpha_is_drawn() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200, "depth": 32})).unwrap();
    let made = s.execute("type.create", json!({"text": "A", "x": 40, "y": 150, "size": 60, "color": [1e6, 0, 0, 5e-6]})).unwrap();
    assert!(width(&made) > 20, "{made}");
}

/// The layer shows its points at half size, so 800 pt as shown would need 1600 pt.
#[test]
fn limits_a_scaled_layer_cannot_show_are_refused() {
    let mut s = session();
    s.execute("type.create", json!({"text": "A", "x": 40, "y": 200, "size": 20})).unwrap();
    s.execute("edit.transform", json!({"scaleX": 50, "scaleY": 50})).unwrap();
    let steps = undo_steps(&s);
    let error = s.execute("type.setStyle", json!({"metricsAsShown": true, "minSize": 800, "maxSize": 1000, "fitWidth": 5000})).unwrap_err().to_string();
    assert!(error.contains("50 %"), "{error}");
    assert_eq!(undo_steps(&s), steps);
}

/// A large vertical scale or an upward warp carries letters out of the box at every size: the text keeps the
/// largest size at which its lines fit, not minSize, and the warning says what stands out.
#[test]
fn letters_out_of_the_box_at_every_size_keep_the_largest_size_whose_lines_fit() {
    let mut s = session();
    let scaled = s.execute("type.create", json!({"text": "Ågj", "box": [20, 20, 500, 100], "fitBox": true, "verticalScale": 1000})).unwrap();
    s.execute("type.create", json!({"text": HEADLINE, "box": [20, 20, 500, 120], "size": 12})).unwrap();
    s.execute("type.warpText", json!({"style": "arcUpper", "bend": 100})).unwrap();
    let warped = s.execute("type.setStyle", json!({"fitBox": true})).unwrap();
    for made in [scaled, warped] {
        assert_eq!(made["fit"]["fits"], false, "{made}");
        assert!(made.get("textCut").is_none(), "{made}");
        let size = made["fit"]["size"].as_f64().unwrap();
        assert!(size > 1.0, "{made}");
        let warning = made["warnings"][0].as_str().unwrap();
        assert!(warning.contains("letters outside") && !warning.contains("minSize"), "{warning}");
        // A little larger, and the lines no longer fit either.
        let larger = s.execute("type.setStyle", json!({"layer": made["layer"], "fitBox": true, "minSize": size + 0.5, "maxSize": size + 0.5})).unwrap();
        let warning = larger["warnings"].as_array().unwrap().last().unwrap().as_str().unwrap();
        assert!(warning.contains("at minSize") && !warning.contains("letters outside"), "{warning}");
    }
}

/// Hanging punctuation stands outside the box on purpose: a quoted line fits with its marks outside.
#[test]
fn hanging_punctuation_is_not_text_outside_the_box() {
    let mut s = session();
    let quoted = "\u{201C}Summer concerts in the harbour.\u{201D}";
    let fit = |s: &mut Session, hanging: bool| {
        s.execute("type.create", json!({"text": quoted, "box": [20, 20, 500, 120], "fitBox": true, "hangingPunctuation": hanging})).unwrap()
    };
    let inside = fit(&mut s, false);
    let hanging = fit(&mut s, true);
    assert_eq!(hanging["fit"]["fits"], true, "{hanging}");
    assert!(hanging.get("warnings").is_none() && hanging.get("textCut").is_none(), "{hanging}");
    // The opening mark is drawn left of the box, and the marks take no room from the letters.
    assert!(hanging["bounds"][0].as_i64().unwrap() < 20, "{hanging}");
    assert!(hanging["fit"]["size"].as_f64() >= inside["fit"]["size"].as_f64(), "{hanging} {inside}");
}

/// Limits as shown are checked in the points the layer holds: twice as large on a layer shown at 200 %, and half on one at 50 %.
#[test]
fn limits_as_shown_are_checked_after_the_layers_scale() {
    let mut s = session();
    s.execute("type.create", json!({"text": "A", "x": 40, "y": 400, "size": 20})).unwrap();
    s.execute("edit.transform", json!({"scaleX": 200, "scaleY": 200})).unwrap();
    let large = s.execute("type.setStyle", json!({"metricsAsShown": true, "fitWidth": 100000, "minSize": 1500, "maxSize": 2000})).unwrap();
    assert_eq!(large["fit"], json!({"size": 2000.0, "width": width(&large), "fits": true}), "{large}");

    s.execute("type.create", json!({"text": "A", "x": 40, "y": 200, "size": 20})).unwrap();
    s.execute("edit.transform", json!({"scaleX": 50, "scaleY": 50})).unwrap();
    let before = s.execute("type.info", json!({})).unwrap();
    let steps = undo_steps(&s);
    for params in [json!({"maxSize": 1000}), json!({"minSize": 700, "maxSize": 900}), json!({"minSize": 0.001})] {
        let mut params = params;
        params.as_object_mut().unwrap().extend([("metricsAsShown".into(), json!(true)), ("fitWidth".into(), json!(5000))]);
        let error = s.execute("type.setStyle", params.clone()).unwrap_err().to_string();
        assert!(error.contains("as shown on this layer") && error.contains("50 %"), "{params}: {error}");
    }
    assert_eq!(undo_steps(&s), steps);
    assert_eq!(s.execute("type.info", json!({})).unwrap()["runs"], before["runs"]);
}

/// Empty or blank text has no size to choose: the fit is refused and nothing changes.
#[test]
fn a_fit_on_blank_text_is_refused() {
    let mut s = session();
    let steps = undo_steps(&s);
    for text in ["", "   ", "\n\t "] {
        for params in [json!({"text": text, "x": 40, "y": 200, "fitWidth": 300}), json!({"text": text, "box": [20, 20, 300, 100], "fitBox": true})] {
            let error = s.execute("type.create", params.clone()).unwrap_err().to_string();
            assert!(error.contains("no text to fit"), "{params}: {error}");
        }
    }
    assert_eq!(undo_steps(&s), steps);
    s.execute("type.create", json!({"text": "  ", "x": 40, "y": 200, "size": 20})).unwrap();
    let (before, steps) = (s.execute("type.info", json!({})).unwrap(), undo_steps(&s));
    let error = s.execute("type.setStyle", json!({"fitWidth": 300, "color": "#ff0000"})).unwrap_err().to_string();
    assert!(error.contains("no text to fit"), "{error}");
    assert_eq!(undo_steps(&s), steps);
    assert_eq!(s.execute("type.info", json!({})).unwrap()["runs"], before["runs"]);
}
