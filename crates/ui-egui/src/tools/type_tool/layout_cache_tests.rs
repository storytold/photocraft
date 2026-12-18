//! #5400: with many type layers on the canvas, a pass with a type edit open (its claimed regions visit every other type
//! layer) and the Type tool's hit test lay out each layer once per document revision, not again on every frame.

use std::sync::Arc;

use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_geom::Point;
use serde_json::json;

use super::layout::{claimed_regions, hit_layer, layout};
use super::mask_replace_selection_tests::{click, new_app};
use crate::PhotocraftApp;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = new_app();
    app.ui.tool = Tool::Type;
    app
}

fn text(app: &mut PhotocraftApp, s: &str, x: f64, y: f64) -> LayerId {
    let made = app.run("type.create", json!({"text": s, "x": x, "y": y, "size": 20, "font": "Inter"})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// The document point in the middle of the first line of layer `id` (untransformed point text).
fn on_first_line(app: &mut PhotocraftApp, id: LayerId) -> (f64, f64) {
    let (l, aff, _) = layout(app, id).unwrap();
    let ln = &l.lines[0];
    let a = aff.apply(Point::new(f64::from(ln.x0), f64::from(ln.baseline - ln.ascent)));
    let b = aff.apply(Point::new(f64::from(ln.x1), f64::from(ln.baseline + ln.descent)));
    ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0)
}

/// Each canvas pass asks the open edit's claimed regions, which visit every other type layer: a second pass over the
/// unchanged document reuses every layer's layout instead of shaping them all again.
#[test]
fn a_second_pass_over_unchanged_type_lays_out_no_layer_again() {
    let mut app = app();
    let ids: Vec<LayerId> = (0..6_i32).map(|k| text(&mut app, &format!("Words on line {k}"), 60.0, 40.0 + 50.0 * f64::from(k))).collect();
    let (x, y) = on_first_line(&mut app, ids[0]);
    click(&mut app, x, y, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(ids[0]), "the click opens the first text");

    // Other tests running in parallel may register fonts in the shared engine, which rightly drops the layouts:
    // measure a window in which the shared font set stayed the same.
    for _ in 0..20 {
        let fonts = photocraft_text::fonts::shared_generation();
        let _ = claimed_regions(&mut app, crate::canvas::CanvasHost::main(0));
        let first: Vec<_> = ids.iter().map(|&id| layout(&mut app, id).unwrap().0).collect();
        let _ = claimed_regions(&mut app, crate::canvas::CanvasHost::main(0));
        let _ = hit_layer(&mut app, 700.0, 380.0);
        let after: Vec<_> = ids.iter().map(|&id| layout(&mut app, id).unwrap().0).collect();
        if photocraft_text::fonts::shared_generation() != fonts {
            continue;
        }
        for ((id, before), after) in ids.iter().zip(&first).zip(&after) {
            assert!(Arc::ptr_eq(before, after), "layer {} was laid out again on an unchanged document", id.0);
        }
        return;
    }
    panic!("the shared fonts changed during every pass");
}

/// The kept layouts belong to one revision: a layer whose text changed is laid out anew, not served the old layout.
#[test]
fn a_changed_layer_is_laid_out_anew() {
    let mut app = app();
    let short = text(&mut app, "ab", 60.0, 60.0);
    let other = text(&mut app, "other", 60.0, 160.0);
    let width = |app: &mut PhotocraftApp, id: LayerId| {
        let (l, _, _) = layout(app, id).unwrap();
        let b = l.bounds().unwrap();
        b[2] - b[0]
    };
    let before = width(&mut app, short);
    let _ = width(&mut app, other);
    app.run("type.edit", json!({"layer": short.0, "text": "ab and many more words after it"})).unwrap();
    assert!(width(&mut app, short) > before, "the longer text lays out wider");
}

/// The cache key also holds the shared font generation: a font registered between two layouts of a document at the
/// same revision (a served or installed font whose layer keeps the pixels its file came with moves no revision) is laid out
/// anew, not served the layout set in the fallback font.
#[test]
fn a_font_registered_at_the_same_revision_lays_the_layer_out_anew() {
    let mut app = app();
    let id = text(&mut app, "Words on a line", 60.0, 60.0);
    let (before, _, _) = layout(&mut app, id).unwrap();
    let revision = app.session.active().unwrap().revision;
    // Under a family of its own, so no other test's fonts change.
    let face = photocraft_text::fonts::INTER_REGULAR.to_vec();
    photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.register_font_data_as(face, "LayoutCacheTestFace");
    assert_eq!(app.session.active().unwrap().revision, revision, "registering a font moves no revision");
    let (after, _, _) = layout(&mut app, id).unwrap();
    assert!(!Arc::ptr_eq(&before, &after), "the layout was kept across a font registration");
}

/// The kept layouts go with their document: once it closes none is kept, so a file reopened under the same document and
/// layer ids at the same revision is laid out anew, not served the closed document's layouts.
#[test]
fn closing_the_document_drops_its_layouts() {
    let mut app = app();
    let id = text(&mut app, "Words on a line", 60.0, 60.0);
    let _ = layout(&mut app, id).unwrap();
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    assert!(app.type_layout.is_some(), "another document opening keeps the layouts until they are asked for");
    app.session.close(0).unwrap();
    app.sync_views();
    assert!(app.type_layout.is_none(), "the closed document's layouts were kept");
}
