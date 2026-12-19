//! #17962: a horizontal scale of 0 % is kept — the glyphs vanish and the layer stays editable — and
//! a vertical scale of 0 % is ignored, instead of both being stored as 1 %.

use serde_json::{Value, json};

use crate::Session;
use crate::doc::{Document, LayerContent};

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    s
}

fn create(s: &mut Session) -> u64 {
    s.execute("type.create", json!({"text": "AB", "size": 40, "x": 20, "y": 60})).unwrap()["layer"].as_u64().unwrap()
}

fn info(s: &mut Session, id: u64) -> Value {
    s.execute("type.info", json!({"layer": id})).unwrap()
}

/// The first run's scales as stored: a fraction of 100 %.
fn scales(s: &mut Session, id: u64) -> (f64, f64) {
    let style = &info(s, id)["runs"][0]["style"];
    (style["horizontal_scale"].as_f64().unwrap(), style["vertical_scale"].as_f64().unwrap())
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

/// The horizontal scale of the document's type layer, after a save and load.
fn reloaded_horizontal_scale(load: impl FnOnce(&Document) -> Document) -> Option<f32> {
    let mut s = session();
    let id = create(&mut s);
    s.execute("type.setStyle", json!({"layer": id, "horizontalScale": 0})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    load(&doc).layers.iter().find_map(|l| match &l.content {
        LayerContent::Text(t) => Some(t.char_runs()[0].style.horizontal_scale),
        _ => None,
    })
}

#[test]
fn a_zero_horizontal_scale_is_kept_and_draws_no_glyphs() {
    let mut s = session();
    let id = create(&mut s);
    s.execute("type.setStyle", json!({"layer": id, "horizontalScale": 0})).unwrap();
    assert_eq!(scales(&mut s, id).0, 0.0, "the 0 % is kept, not widened to 1 %");

    // Nothing is drawn: the glyphs collapse horizontally, so the ink has no width (or no ink).
    if let Some(bounds) = info(&mut s, id)["bounds"].as_array() {
        let (x0, x1) = (bounds[0].as_f64().unwrap(), bounds[2].as_f64().unwrap());
        assert!((x1 - x0).abs() < 0.01, "the glyphs vanish: {bounds:?}");
    }

    // Still editable: a later scale takes effect on the same layer.
    s.execute("type.setStyle", json!({"layer": id, "horizontalScale": 50})).unwrap();
    assert_eq!(scales(&mut s, id).0, 0.5, "the layer takes a new scale");
}

#[test]
fn a_zero_vertical_scale_is_ignored_and_records_no_state() {
    let mut s = session();
    let id = create(&mut s);
    s.execute("type.setStyle", json!({"layer": id, "verticalScale": 40})).unwrap();
    let before = states(&s);

    let r = s.execute("type.setStyle", json!({"layer": id, "verticalScale": 0})).unwrap();
    assert!((scales(&mut s, id).1 - 0.4).abs() < 1e-6, "the value stays as it was");
    assert!((r["runs"][0]["style"]["vertical_scale"].as_f64().unwrap() - 0.4).abs() < 1e-6, "the answer reports the kept value");
    assert_eq!(states(&s), before, "the ignored scale records no history state");
}

#[test]
fn a_scale_below_one_percent_becomes_one() {
    let mut s = session();
    let id = create(&mut s);
    s.execute("type.setStyle", json!({"layer": id, "horizontalScale": 0.5, "verticalScale": 0.5})).unwrap();
    let (horizontal, vertical) = scales(&mut s, id);
    assert!((horizontal - 0.01).abs() < 1e-6 && (vertical - 0.01).abs() < 1e-6, "0,5 % becomes 1 % in both fields: {horizontal}, {vertical}");
}

/// A tab in a 0 % run makes the tab-settling divisor zero: the layout must keep the safe spacing
/// instead of shaping with an infinite letter spacing (NaN glyph advances and line extents).
#[test]
fn a_tab_in_a_zero_scale_run_keeps_finite_positions() {
    use photocraft_doc::TextLayer;
    use photocraft_doc::text::{CharStyle, TextRun, TextShape};

    let text = "a\tb";
    let layer = TextLayer {
        text: text.into(),
        font_family: "Inter".into(),
        size_pt: 20.0,
        shape: TextShape::Box { x: 0.0, y: 0.0, width: 300.0, height: 100.0 },
        runs: vec![TextRun { len: text.len(), style: CharStyle { horizontal_scale: 0.0, ..Default::default() } }],
        ..Default::default()
    };
    let layout = photocraft_text::TextEngine::new().layout(&layer, 72.0);
    assert!(layout.lines.iter().all(|l| l.x0.is_finite() && l.x1.is_finite()), "{:?}", layout.lines);
    assert!(layout.clusters.iter().all(|c| c.x.is_finite() && c.advance.is_finite()), "{:?}", layout.clusters);
    // The tab still reaches its stop; the zero-width glyphs after it land on the stop.
    let b = layout.clusters.iter().find(|c| c.range.start == 2).unwrap();
    assert!((b.x - 36.0).abs() < 0.05, "{b:?}");
    assert!(b.advance.abs() < 0.05, "the 0 % glyph has no width: {b:?}");
}

#[test]
fn a_zero_horizontal_scale_survives_pcraft_and_psd() {
    assert_eq!(
        reloaded_horizontal_scale(|doc| photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(doc, &Default::default()).unwrap()).unwrap()),
        Some(0.0),
        ".pcraft keeps the 0 %"
    );
    assert_eq!(
        reloaded_horizontal_scale(|doc| photocraft_io::import("scale-zero.psd", &photocraft_io::export(doc, "psd", &Default::default()).unwrap().bytes)
            .unwrap()
            .document),
        Some(0.0),
        "the PSD keeps the 0 %"
    );
}
