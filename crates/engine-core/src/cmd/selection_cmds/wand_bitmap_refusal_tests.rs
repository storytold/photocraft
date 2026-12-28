//! #27202: `select.magicWand` refuses a Bitmap document, whatever the mode and wherever the point,
//! and changes neither the selection nor the history. Every other colour mode keeps selecting.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Size;

use super::*;

const SQUARE: Rect = Rect::new(20, 20, 44, 44);

/// A 64 x 64 white document of `mode` with a black square.
fn session(mode: ColorMode) -> Session {
    let mut doc = Document::with_background("t", Size::new(64, 64), mode, SampleType::U8, Color::WHITE);
    let bg = doc.layers[0].surface_mut().unwrap();
    let black = photocraft_raster::from_rgba(&bg.format(), [0.0, 0.0, 0.0, 1.0]);
    bg.fill_rect(SQUARE, &black);
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn bounds(s: &Session) -> Option<Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

#[test]
fn a_bitmap_document_is_refused_and_nothing_changes() {
    for selected in [false, true] {
        for mode in ["replace", "add", "subtract", "intersect"] {
            for (x, y) in [(32, 32), (-1, -1)] {
                let mut s = session(ColorMode::Bitmap);
                if selected {
                    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
                }
                let (before, n) = (bounds(&s), steps(&s));
                let case = format!("{mode} at {x},{y}, selected {selected}");
                let err = s.execute("select.magicWand", json!({"x": x, "y": y, "mode": mode})).unwrap_err().to_string();
                for word in ["Magic Wand", "Bitmap", "Grayscale"] {
                    assert!(err.contains(word), "{case}: {err:?} names {word}");
                }
                assert_eq!(bounds(&s), before, "{case}: selection unchanged");
                assert_eq!(steps(&s), n, "{case}: no history step");
            }
        }
    }
}

/// A selection moved but not yet dropped keeps floating: the refusal comes before the drop, which would add a step.
#[test]
fn a_refused_click_leaves_a_floating_selection_floating() {
    let mut s = session(ColorMode::Bitmap);
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 2})).unwrap();
    let (before, n) = (bounds(&s), steps(&s));
    s.execute("select.magicWand", json!({"x": 32, "y": 32})).unwrap_err();
    assert_eq!(crate::float_cmds::floating(s.active().unwrap()).map(|f| f.offset), Some((3, 2)), "the piece still floats");
    assert_eq!(bounds(&s), before, "selection unchanged");
    assert_eq!(steps(&s), n, "no history step");
}

#[test]
fn every_other_mode_keeps_selecting() {
    use ColorMode::*;
    for mode in [Rgb, Grayscale, Indexed, Cmyk, Lab, Duotone, Multichannel] {
        let mut s = session(mode);
        let n = steps(&s);
        s.execute("select.magicWand", json!({"x": 32, "y": 32, "antiAlias": false})).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
        assert_eq!(bounds(&s), Some(SQUARE), "{mode:?}: the square");
        assert_eq!(steps(&s), n + 1, "{mode:?}: one history step");
    }
}
