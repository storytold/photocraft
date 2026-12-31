//! #31818: Save Selection with `"document": "new"` puts the selection into a new Multichannel document, and a
//! `document` it does not understand is refused instead of saving into the active document.
//!
//! The checks of the new document's channel (ink = the unselected amount, drawn as the selection) follow the tests
//! of #12877 by ljkx.

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

const SAVE: &str = "select.saveSelection";

/// A 24×16 document in `mode` at `depth` bits and 300 ppi, with a soft-edged selection: partial values as well as 0
/// and 1.
fn source(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 16, "mode": mode, "depth": depth, "resolution": 300})).unwrap();
    s.edit("select", |doc, _| {
        let mut selection = Surface::new(PixelFormat::GRAY8);
        selection.fill_rect(Rect::new(3, 3, 17, 13), &[0.25]);
        selection.fill_rect(Rect::new(4, 4, 16, 12), &[0.5]);
        selection.fill_rect(Rect::new(5, 5, 15, 11), &[1.0]);
        doc.selection = Some(selection);
        Ok(())
    })
    .unwrap();
    s
}

/// The selection of document `i` over its canvas, row by row.
fn selection_plane(s: &Session, i: usize) -> Vec<f32> {
    let doc = &s.documents()[i].doc;
    let mut plane = Vec::new();
    doc.selection.as_ref().expect("a selection").read_region_into(doc.bounds(), &mut plane);
    plane
}

#[test]
fn new_document_is_a_multichannel_image_of_the_selection() {
    for mode in ["rgb", "cmyk", "lab"] {
        for (depth, sample) in [(8, SampleType::U8), (16, SampleType::U16), (32, SampleType::F32)] {
            if depth == 32 && mode != "rgb" {
                // A 32-bit image is RGB or Grayscale.
                continue;
            }
            let what = format!("{mode}, {depth} bit");
            let mut s = source(mode, depth);
            let selection = selection_plane(&s, 0);
            assert!(selection.iter().any(|v| *v > 0.0 && *v < 1.0), "{what}: the selection has partial values");
            let source_doc = s.documents()[0].doc.clone();
            let steps = s.active().unwrap().history.past_len();
            let reply = s.execute(SAVE, json!({"document": "new"})).unwrap();
            assert_eq!(reply, json!({"channel": 0, "name": "Alpha 1", "document": 1}), "{what}");
            assert_eq!((s.documents().len(), s.active_index()), (2, Some(1)), "{what}: the new document is the active one");
            let st = &s.documents()[1];
            let doc = &st.doc;
            assert_eq!(doc.name, "Untitled-1", "{what}");
            assert_eq!(doc.mode, ColorMode::Multichannel, "{what}");
            assert_eq!((doc.size, doc.depth, doc.resolution_dpi), (source_doc.size, sample, 300.0), "{what}: size, depth and resolution of the source");
            assert!(doc.icc_profile.is_none(), "{what}: no colour profile");
            assert!(doc.selection.is_none(), "{what}: no selection");
            assert!(doc.layers.is_empty(), "{what}: only the channel");
            assert!(!st.at_saved_revision(), "{what}: unsaved");
            assert_eq!(doc.channels.len(), 1, "{what}");
            let channel = &doc.channels[0];
            assert_eq!(channel.name, "Alpha 1", "{what}");
            assert_eq!(channel.spot, Some((Color::BLACK, 0.0)), "{what}: a black ink");
            assert_eq!(channel.surface.format(), PixelFormat::new(ColorMode::Grayscale, sample, false), "{what}");
            // Ink is the unselected amount, so the image is white inside the selection and black outside.
            let mut ink = Vec::new();
            channel.surface.read_region_into(doc.bounds(), &mut ink);
            let tolerance = if depth == 32 { 1e-6 } else { 0.5 / 255.0 + 1e-6 };
            for (k, (ink, selected)) in ink.iter().zip(&selection).enumerate() {
                assert!((ink - (1.0 - selected)).abs() <= tolerance, "{what}, pixel {k}: ink {ink} for selection {selected}");
            }
            let shown = photocraft_compose::flatten(doc);
            let at = |x: usize, y: usize| shown.px[y * 24 + x];
            assert!(at(10, 8)[..3].iter().all(|c| *c > 0.99), "{what}: white inside the selection, {:?}", at(10, 8));
            assert!(at(0, 0)[..3].iter().all(|c| *c < 0.01), "{what}: black outside, {:?}", at(0, 0));
            // The source: no channel, no history step, the selection as it was; nothing else changed either.
            let src = &s.documents()[0];
            assert!(src.doc == source_doc, "{what}: the source is unchanged");
            assert!(src.doc.channels.is_empty(), "{what}: the source gets no channel");
            assert_eq!(src.history.past_len(), steps, "{what}: the source gets no history step");
            assert_eq!(selection_plane(&s, 0), selection, "{what}: the source keeps its selection");
        }
    }
}

#[test]
fn the_typed_name_names_the_channel() {
    let long = "n".repeat(300);
    for (typed, want) in [
        (json!("Keep"), "Keep".to_owned()),
        (json!("  Keep "), "  Keep ".to_owned()),
        (json!("   "), "Alpha 1".to_owned()),
        (json!(""), "Alpha 1".to_owned()),
        (json!("Alpha 7"), "Alpha 1".to_owned()),
        (json!(long), "n".repeat(255)),
    ] {
        let mut s = source("rgb", 8);
        let reply = s.execute(SAVE, json!({"document": "new", "channel": "new", "operation": "new", "name": typed})).unwrap();
        assert_eq!(reply["name"], json!(want), "{typed}");
        assert_eq!(s.documents()[1].doc.channels[0].name, want, "{typed}");
    }
}

/// The opening snapshot (the history's first state) and nothing to undo: the list shows one state, "Save Selection".
#[test]
fn the_new_documents_history_is_save_selection() {
    let mut s = source("rgb", 8);
    s.execute(SAVE, json!({"document": "new"})).unwrap();
    let history = &s.active().unwrap().history;
    assert_eq!(history.entries(), ["Save Selection"]);
    assert_eq!(history.past_len(), 0, "nothing to undo in the new document");
}

#[test]
fn the_source_gets_no_channel_and_no_step() {
    let mut s = source("rgb", 8);
    let before = s.documents()[0].history.entries();
    s.execute(SAVE, json!({"document": "new", "name": "Keep"})).unwrap();
    let src = &s.documents()[0];
    assert!(src.doc.channels.is_empty());
    assert_eq!(src.history.entries(), before);
    assert!(src.doc.selection.is_some());
}

/// Each save makes its own document with the next free name.
#[test]
fn each_new_document_takes_the_next_untitled_name() {
    let mut s = source("rgb", 8);
    s.execute(SAVE, json!({"document": "new"})).unwrap();
    s.set_active(0);
    let reply = s.execute(SAVE, json!({"document": "new"})).unwrap();
    assert_eq!(reply["document"], 2);
    let names: Vec<&str> = s.documents().iter().skip(1).map(|st| st.doc.name.as_str()).collect();
    assert_eq!(names, ["Untitled-1", "Untitled-2"]);
}

fn state(s: &Session) -> (usize, Option<usize>, Vec<usize>, Vec<usize>) {
    let docs = s.documents();
    (docs.len(), s.active_index(), docs.iter().map(|st| st.doc.channels.len()).collect(), docs.iter().map(|st| st.history.past_len()).collect())
}

/// Before, any `document` that was not a number saved into the active document.
#[test]
fn a_document_that_is_not_understood_is_refused_and_saves_nothing() {
    let mut s = source("rgb", 8);
    let before = state(&s);
    let values: [Value; 11] =
        [json!("News"), json!("NEW"), json!("active"), json!(""), json!("1"), json!("0"), json!(-1), json!(0.5), json!(true), json!({}), json!([0])];
    for document in values {
        let reply = s.execute(SAVE, json!({"document": document}));
        assert!(reply.is_err(), "{document}: {reply:?}");
        assert_eq!(state(&s), before, "{document}: no document, no channel, no step");
    }
    // An index no document has is refused as before.
    assert!(s.execute(SAVE, json!({"document": 7})).is_err());
    assert_eq!(state(&s), before);
}

/// What was understood before still is: no `document`, `null`, and the index of an open document (also as 0.0).
#[test]
fn an_open_documents_index_still_saves_there() {
    for document in [Value::Null, json!(0), json!(0.0)] {
        let mut s = source("rgb", 8);
        let reply = s.execute(SAVE, json!({"document": document})).unwrap();
        assert_eq!(reply, json!({"channel": 0, "name": "Alpha 1", "document": 0}), "{document}");
        assert_eq!(s.documents().len(), 1, "{document}");
    }
}

/// A new document has no channel to replace or combine with.
#[test]
fn new_takes_only_a_new_channel_and_the_new_operation() {
    let mut s = source("rgb", 8);
    s.execute(SAVE, json!({"name": "Mine"})).unwrap();
    let before = state(&s);
    for params in [
        json!({"document": "new", "channel": 0}),
        json!({"document": "new", "channel": "Mine"}),
        json!({"document": "new", "channel": "mask"}),
        json!({"document": "new", "channel": "Mine", "operation": "replace"}),
        json!({"document": "new", "operation": "replace"}),
        json!({"document": "new", "operation": "add"}),
        json!({"document": "new", "operation": "intersect"}),
        json!({"document": "new", "operation": "bogus"}),
    ] {
        assert!(s.execute(SAVE, params.clone()).is_err(), "{params}");
        assert_eq!(state(&s), before, "{params}: no document made");
    }
}
