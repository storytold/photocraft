use photocraft_doc::{BlendRange, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::color_cmds::ColorExt;

fn session(width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "resolution": 72, "background": "white"})).unwrap();
    s
}

fn text(s: &mut Session, name: &str, words: &str, at: [i32; 2], size: u32, color: &str) -> u64 {
    let made = s.execute("type.create", json!({"text": words, "name": name, "x": at[0], "y": at[1], "size": size, "color": color})).unwrap();
    made["layer"].as_u64().unwrap()
}

fn block(s: &mut Session, rect: [i32; 4], color: &str) {
    s.execute("shape.create", json!({"kind": "rect", "rect": rect, "fill": color})).unwrap();
}

fn check(s: &mut Session, params: Value) -> Value {
    s.execute("document.checkLayout", params).unwrap()
}

/// The findings, as `(kind, layer name)`.
fn kinds(report: &Value) -> Vec<(&str, &str)> {
    report["findings"].as_array().unwrap().iter().map(|f| (f["kind"].as_str().unwrap(), f["name"].as_str().unwrap())).collect()
}

#[test]
fn a_clean_layout_has_no_findings() {
    let mut s = session(600, 400);
    block(&mut s, [0, 200, 600, 200], "#103050");
    text(&mut s, "Head", "Harvest supper", [40, 90], 48, "#202020");
    // Close lines of two layers, and light text on the dark block.
    text(&mut s, "Sub", "Saturday at six", [40, 125], 24, "#202020");
    text(&mut s, "Foot", "Bring a plate to share", [40, 300], 20, "#ffffff");
    let report = check(&mut s, json!({"margin": 20}));
    assert_eq!(report["findings"], json!([]), "{report}");
    assert_eq!(report["unchecked"], json!([]), "{report}");
    assert_eq!(report["checked"]["texts"], 3);
}

#[test]
fn cut_text_reports_the_box_it_needs() {
    let mut s = session(640, 480);
    s.execute("type.create", json!({"text": "Enormous headline that cannot fit", "name": "Head", "box": [20, 20, 200, 80], "size": 40})).unwrap();
    let report = check(&mut s, json!({}));
    assert_eq!(kinds(&report), [("layout.text-overflow", "Head")], "{report}");
    let needed = &report["findings"][0]["heightNeeded"];
    assert!(needed.as_f64().unwrap() > 80.0);
    assert!(report["findings"][0]["message"].as_str().unwrap().contains(&needed.to_string()), "{report}");
}

#[test]
fn text_past_an_edge_says_how_far() {
    let mut s = session(640, 640);
    let head = text(&mut s, "Head", "Harvest supper", [420, 120], 60, "#000000");
    let report = check(&mut s, json!({}));
    assert_eq!(kinds(&report), [("layout.text-outside", "Head")], "{report}");
    let by = report["findings"][0]["sides"]["right"].as_i64().unwrap();
    // Moved by that much, it fits.
    s.execute("edit.transform", json!({"layer": head, "dx": -by})).unwrap();
    assert_eq!(check(&mut s, json!({}))["findings"], json!([]));
    // And then it is right at the edge.
    let near = check(&mut s, json!({"margin": 30}));
    assert_eq!(kinds(&near), [("layout.margin", "Head")], "{near}");
    // The margin is exact: a pixel less room than asked for counts.
    let bounds = &report["findings"][0]["bounds"];
    let left = bounds[0].as_i64().unwrap() - by;
    assert!(left > 0 && bounds[1].as_i64().unwrap() > 0);
    let sides = &check(&mut s, json!({"margin": left + 1}))["findings"][0]["sides"];
    assert_eq!(sides["left"], 1, "{sides}");
}

#[test]
fn text_at_the_edge_is_no_distance_below_zero_from_it() {
    let mut s = session(640, 640);
    let head = text(&mut s, "Head", "Harvest supper", [420, 120], 60, "#000000");
    let by = check(&mut s, json!({}))["findings"][0]["sides"]["right"].as_i64().unwrap();
    // One pixel past the right edge is anti-aliasing, not text outside, but it is in the margin.
    s.execute("edit.transform", json!({"layer": head, "dx": 1 - by})).unwrap();
    let report = check(&mut s, json!({"margin": 30}));
    assert_eq!(kinds(&report), [("layout.margin", "Head")], "{report}");
    let found = &report["findings"][0];
    assert_eq!(found["sides"]["right"], 31, "{found}");
    let message = found["message"].as_str().unwrap();
    assert!(message.contains("0px from the right") && !message.contains('-'), "{message}");
}

#[test]
fn a_hidden_layer_that_is_asked_for_is_listed() {
    let mut s = session(600, 200);
    let gone = text(&mut s, "Gone", "Harvest supper", [700, 100], 40, "#000000");
    text(&mut s, "Head", "Saturday at six", [40, 100], 40, "#000000");
    s.execute("layer.setProps", json!({"layer": gone, "visible": false})).unwrap();
    let report = check(&mut s, json!({"layers": ["Gone", "Head"]}));
    assert_eq!(report["findings"], json!([]), "{report}");
    assert_eq!(report["unchecked"], json!([{"kind": "all", "layer": gone, "name": "Gone", "reason": "the layer is hidden, so none of it shows"}]), "{report}");
    assert_eq!(report["checked"]["texts"], 1, "{report}");
    // Not asked for, it is left out quietly.
    assert_eq!(check(&mut s, json!({}))["unchecked"], json!([]));
}

#[test]
fn an_overlap_is_filed_on_the_layer_asked_for() {
    let mut s = session(600, 200);
    let lower = text(&mut s, "Lower", "Harvest supper", [40, 100], 40, "#000000");
    let upper = text(&mut s, "Upper", "Saturday at six", [60, 110], 40, "#000000");
    let overlap = |s: &mut Session, asked: &str| {
        let report = check(s, json!({"layers": [asked]}));
        let found: Vec<Value> = report["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "layout.text-overlap").cloned().collect();
        assert_eq!(found.len(), 1, "{report}");
        found[0].clone()
    };
    let on_lower = overlap(&mut s, "Lower");
    assert_eq!((&on_lower["name"], &on_lower["layer"]), (&json!("Lower"), &json!(lower)), "{on_lower}");
    assert_eq!((&on_lower["otherName"], &on_lower["other"]), (&json!("Upper"), &json!(upper)), "{on_lower}");
    let on_upper = overlap(&mut s, "Upper");
    assert_eq!((&on_upper["name"], &on_upper["layer"]), (&json!("Upper"), &json!(upper)), "{on_upper}");
    assert_eq!((&on_upper["otherName"], &on_upper["other"]), (&json!("Lower"), &json!(lower)), "{on_upper}");
}

#[test]
fn a_big_word_off_the_edge_is_one_note() {
    let mut s = session(600, 400);
    text(&mut s, "Deco", "HARVEST", [150, 300], 200, "#eeeeee");
    text(&mut s, "Head", "Saturday at six", [170, 270], 24, "#000000");
    let report = check(&mut s, json!({}));
    assert_eq!(kinds(&report), [("layout.text-outside", "Deco")], "{report}");
    assert_eq!(report["counts"], json!({"high": 0, "medium": 0, "low": 1}));
}

#[test]
fn an_unspaced_line_of_han_is_not_one_word() {
    let mut s = session(600, 400);
    text(&mut s, "Head", "新商品が本日発売", [150, 300], 200, "#eeeeee");
    let report = check(&mut s, json!({}));
    let outside: Vec<&Value> = report["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "layout.text-outside").collect();
    assert_eq!(outside.len(), 1, "{report}");
    assert_eq!(outside[0]["severity"], "high", "{report}");
}

#[test]
fn layers_may_bleed_but_not_lie_wholly_outside() {
    let mut s = session(300, 200);
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [-60, -60, 200, 200], "fill": "#ff8800", "name": "Bleed"})).unwrap();
    assert_eq!(check(&mut s, json!({}))["findings"], json!([]));
    s.execute("shape.create", json!({"kind": "rect", "rect": [400, 20, 50, 50], "fill": "#ff8800", "name": "Lost"})).unwrap();
    text(&mut s, "Gone", "Nowhere", [500, 100], 20, "#000000");
    let report = check(&mut s, json!({}));
    let mut found = kinds(&report);
    found.sort_unstable();
    assert_eq!(found, [("layout.outside", "Lost"), ("layout.text-outside", "Gone")], "{report}");
}

#[test]
fn text_is_held_against_its_artboard() {
    let mut s = session(200, 200);
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 200, 200], "name": "One", "background": "white"})).unwrap();
    let two = s.execute("layer.new.artboard", json!({"rect": [300, 0, 200, 200], "name": "Two", "background": "white"})).unwrap()["layer"].clone();
    let id = text(&mut s, "Wide", "Harvest supper", [420, 100], 24, "#000000");
    s.execute("layer.moveTo", json!({"layer": id, "target": two, "position": "into"})).unwrap();
    let report = check(&mut s, json!({}));
    assert_eq!(kinds(&report), [("layout.text-outside", "Wide")], "{report}");
    assert!(report["findings"][0]["message"].as_str().unwrap().contains("artboard \"Two\""), "{report}");
}

#[test]
fn text_over_text_is_reported_on_the_upper_layer() {
    let mut s = session(600, 200);
    let lower = text(&mut s, "Lower", "Harvest supper", [40, 100], 40, "#000000");
    text(&mut s, "Upper", "Saturday at six", [60, 110], 40, "#000000");
    let report = check(&mut s, json!({}));
    let overlaps: Vec<&Value> = report["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "layout.text-overlap").collect();
    assert_eq!(overlaps.len(), 1, "{report}");
    assert_eq!((&overlaps[0]["name"], &overlaps[0]["other"]), (&json!("Upper"), &json!(lower)));
    // A card between the two hides the lower one.
    let mut s = session(600, 200);
    text(&mut s, "Lower", "Harvest supper", [40, 100], 40, "#000000");
    block(&mut s, [20, 40, 560, 120], "#ffffff");
    text(&mut s, "Upper", "Saturday at six", [60, 110], 40, "#000000");
    let report = check(&mut s, json!({}));
    assert_eq!(report["findings"], json!([]), "{report}");
    // A picture clipped to the letters does not hide them.
    let mut s = session(600, 200);
    text(&mut s, "Lower", "Harvest supper", [40, 100], 40, "#000000");
    text(&mut s, "Upper", "Saturday at six", [60, 110], 40, "#000000");
    block(&mut s, [0, 0, 600, 200], "#103050");
    s.execute("layer.createClippingMask", json!({})).unwrap();
    assert_eq!(kinds(&check(&mut s, json!({})))[0], ("layout.text-overlap", "Upper"));
    // The same words again are a shadow made by hand.
    let mut s = session(600, 200);
    text(&mut s, "Shadow", "Harvest supper", [43, 103], 40, "#bbbbbb");
    text(&mut s, "Head", "Harvest supper", [40, 100], 40, "#000000");
    let report = check(&mut s, json!({}));
    assert!(kinds(&report).iter().all(|(kind, _)| *kind != "layout.text-overlap"), "{report}");
}

#[test]
fn contrast_is_read_from_the_pixels_and_the_worst_area_counts() {
    let mut s = session(800, 200);
    // Dark on the left, light under the end of the line only.
    block(&mut s, [0, 0, 800, 200], "#202020");
    block(&mut s, [240, 0, 560, 200], "#e0e0e0");
    text(&mut s, "Line", "Bring a plate to share with everyone", [20, 100], 20, "#ffffff");
    let report = check(&mut s, json!({}));
    assert_eq!(kinds(&report), [("color.contrast", "Line")], "{report}");
    let found = &report["findings"][0];
    assert_eq!((&found["foreground"], &found["background"]), (&json!("#FFFFFF"), &json!("#E0E0E0")), "{found}");
    assert!(found["ratio"].as_f64().unwrap() < 2.0 && found["needed"] == 4.5, "{found}");
    let share = found["share"].as_f64().unwrap();
    assert!(share > 0.0 && share < 1.0, "{found}");
}

#[test]
fn a_shadow_that_sets_the_letters_off_counts() {
    let mut s = session(600, 200);
    block(&mut s, [0, 0, 600, 200], "#e0e0e0");
    let line = text(&mut s, "Line", "Harvest supper", [20, 100], 40, "#ffffff");
    assert_eq!(kinds(&check(&mut s, json!({}))), [("color.contrast", "Line")]);
    s.execute("layer.layerStyle.dropShadow", json!({"layer": line, "opacity": 100, "distance": 0, "size": 8, "spread": 90})).unwrap();
    let report = check(&mut s, json!({}));
    assert_eq!(report["findings"], json!([]), "{report}");
}

#[test]
fn large_text_has_its_own_limit_and_opacity_counts() {
    let mut s = session(600, 200);
    // #888888 on white is about 3.5:1.
    text(&mut s, "Big", "Harvest", [20, 80], 48, "#888888");
    let small = text(&mut s, "Small", "Saturday at six", [20, 150], 14, "#888888");
    assert_eq!(kinds(&check(&mut s, json!({}))), [("color.contrast", "Small")]);
    let strict = check(&mut s, json!({"minContrast": 4.5, "layers": ["Big"]}));
    assert_eq!(kinds(&strict), [("color.contrast", "Big")], "{strict}");
    s.execute("type.setStyle", json!({"layer": small, "color": "#000000"})).unwrap();
    assert_eq!(check(&mut s, json!({}))["findings"], json!([]));
    s.execute("layer.setProps", json!({"layer": small, "opacity": 0.3})).unwrap();
    assert_eq!(kinds(&check(&mut s, json!({}))), [("color.contrast", "Small")]);
}

#[test]
fn what_cannot_be_judged_is_listed() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200, "resolution": 72, "background": "transparent"})).unwrap();
    text(&mut s, "Free", "Harvest", [20, 80], 40, "#ffffff");
    let report = check(&mut s, json!({}));
    assert_eq!(report["findings"], json!([]), "{report}");
    assert_eq!((&report["unchecked"][0]["name"], &report["unchecked"][0]["kind"]), (&json!("Free"), &json!("color.contrast")), "{report}");
    // Text under an opaque layer is covered, not low in contrast.
    block(&mut s, [0, 0, 400, 200], "#103050");
    let report = check(&mut s, json!({}));
    assert_eq!(report["findings"], json!([]), "{report}");
    // Also in the colour of what covers it, which on its own is a contrast of 1.
    text(&mut s, "Same", "Harvest", [20, 80], 40, "#103050");
    assert_eq!(kinds(&check(&mut s, json!({}))), [("color.contrast", "Same")]);
    block(&mut s, [0, 0, 400, 200], "#103050");
    let report = check(&mut s, json!({}));
    assert_eq!(report["findings"], json!([]), "{report}");
    assert!(!report["unchecked"].as_array().unwrap().is_empty(), "{report}");
}

#[test]
fn fonts_that_are_missing_or_lack_a_character_are_named() {
    let mut s = session(600, 200);
    s.execute("type.create", json!({"text": "Harvest", "name": "Head", "x": 20, "y": 80, "size": 40, "font": "Definitely Not Installed 33212"})).unwrap();
    let report = check(&mut s, json!({}));
    assert_eq!(kinds(&report), [("type.missing-font", "Head")], "{report}");
    assert_eq!(report["findings"][0]["font"], "Definitely Not Installed 33212");
    // A private-use character is in no font: a box, or a stand-in font where one maps it.
    let mut s = session(600, 200);
    text(&mut s, "Odd", "Harvest \u{E9A7}", [20, 80], 40, "#000000");
    let report = check(&mut s, json!({}));
    let found = kinds(&report);
    assert!(matches!(found.as_slice(), [("type.missing-glyph" | "type.fallback-font", "Odd")]), "{report}");
    assert_eq!(report["findings"][0]["characters"], "\u{E9A7}");
}

#[test]
fn an_automation_session_reads_no_profile_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    std::fs::write(&file, craft_cms::Builtin::DisplayP3.profile().to_bytes().as_slice()).unwrap();
    let mut s = session(300, 100);
    text(&mut s, "Line", "Harvest", [20, 60], 20, "#d07060");
    s.edit("Untag", |doc, _| {
        doc.icc_profile = None;
        Ok(())
    })
    .unwrap();
    let ratio = |s: &mut Session| check(s, json!({}))["findings"][0]["ratio"].as_f64().unwrap();
    let srgb = ratio(&mut s);
    s.color_mut().settings.working_rgb = file.to_string_lossy().into_owned();
    assert_ne!(ratio(&mut s), srgb);
    assert_eq!(check(&mut s, json!({}))["unchecked"], json!([]));
    s.authorize = Some(|_, _| Ok(()));
    assert_eq!(ratio(&mut s), srgb);
    // And the report says so.
    let report = check(&mut s, json!({}));
    assert!(report["unchecked"][0]["reason"].as_str().unwrap().contains("default profile"), "{report}");
}

#[test]
fn text_without_a_picture_lists_every_check_it_misses() {
    let mut s = session(300, 100);
    let line = text(&mut s, "Line", "Harvest", [20, 60], 20, "#000000");
    s.edit("Drop picture", |doc, _| {
        if let LayerContent::Text(t) = &mut doc.layer_mut(LayerId(line)).unwrap().content {
            t.cache = None;
        }
        Ok(())
    })
    .unwrap();
    let missed = |report: Value| report["unchecked"].as_array().unwrap().iter().map(|u| u["kind"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
    let always = ["layout.text-outside", "layout.text-overlap", "color.contrast"];
    assert_eq!(missed(check(&mut s, json!({}))), always);
    assert_eq!(missed(check(&mut s, json!({"margin": 10}))), [&always[..], &["layout.margin"]].concat());
}

/// Shows the pixels of `layer` whose own value is `from` to `to`.
fn show_range(s: &mut Session, layer: u64, from: u8, to: u8) {
    s.edit("Blend If", |doc, _| {
        let this = BlendRange { black: [from; 2], white: [to; 2] };
        doc.layer_mut(LayerId(layer)).unwrap().blend_if.set(0, [this, BlendRange::FULL]);
        Ok(())
    })
    .unwrap();
}

#[test]
fn blend_if_is_judged_by_the_letters_own_colour() {
    let mut s = session(600, 200);
    text(&mut s, "Lower", "Harvest supper", [40, 100], 40, "#606060");
    let upper = text(&mut s, "Upper", "Saturday at six", [60, 110], 40, "#606060");
    let overlaps = |s: &mut Session| kinds(&check(s, json!({}))).contains(&("layout.text-overlap", "Upper"));
    show_range(&mut s, upper, 50, 200);
    assert!(overlaps(&mut s));
    // The range hides these letters.
    show_range(&mut s, upper, 150, 200);
    assert!(!overlaps(&mut s));

    let mut s = session(300, 100);
    let line = text(&mut s, "Line", "Harvest", [20, 60], 40, "#ffffff");
    show_range(&mut s, line, 50, 255);
    let report = check(&mut s, json!({}));
    assert_eq!(kinds(&report), [("color.contrast", "Line")], "{report}");
    assert_eq!(report["findings"][0]["ratio"], 1.0);
    show_range(&mut s, line, 0, 50);
    assert_eq!(check(&mut s, json!({}))["findings"], json!([]));
}

#[test]
fn checking_changes_nothing() {
    let mut s = session(640, 240);
    text(&mut s, "Head", "Harvest supper", [420, 120], 60, "#dddddd");
    let (before, state) = (s.active().unwrap().doc.clone(), s.execute("document.inspect", json!({})).unwrap());
    assert!(!check(&mut s, json!({}))["findings"].as_array().unwrap().is_empty());
    assert!(s.active().unwrap().doc == before);
    assert_eq!(s.execute("document.inspect", json!({})).unwrap(), state);
    assert!(s.execute("document.checkLayout", json!({"layers": ["Nobody"]})).is_err());
}

#[test]
fn a_floating_piece_stays_and_is_checked_where_it_is_shown() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "background": "transparent"})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.edit("Paint", |doc, _| {
        doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    assert_eq!(check(&mut s, json!({}))["findings"], json!([]));
    s.execute("select.float", json!({"dx": 200, "dy": 0})).unwrap();
    let st = s.active().unwrap();
    let (before, steps) = (st.doc.clone(), st.history.past_len());
    let report = check(&mut s, json!({}));
    assert_eq!(report["findings"][0]["kind"], "layout.outside", "{report}");
    let st = s.active().unwrap();
    assert!(st.doc == before && st.history.past_len() == steps);
    assert_eq!(crate::float_cmds::floating(st).unwrap().offset, (200, 0));
}

/// Not a limit, a number to read: `cargo test --release … check_speed -- --ignored --nocapture`.
#[test]
#[ignore = "prints how long a 4000 px document with 40 layers takes"]
fn check_speed() {
    let mut s = session(4000, 4000);
    for i in 0..20 {
        block(&mut s, [i * 150, i * 150, 1200, 1000], "#d0e0f0");
        let words = "Bring a plate to share with everyone, and a chair if you have one. ".repeat(6);
        s.execute("type.create", json!({"text": words, "name": format!("Text {i}"), "box": [100 + (i % 2) * 1900, 80 + (i / 2) * 390, 1700, 360], "size": 48}))
            .unwrap();
    }
    let started = std::time::Instant::now();
    let report = check(&mut s, json!({}));
    let checked = started.elapsed();
    let started = std::time::Instant::now();
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds());
    println!("{checked:?}, {} findings; one render of the document takes {:?}", report["findings"].as_array().unwrap().len(), started.elapsed());
}
