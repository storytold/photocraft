//! #29709: every guide keeps its own colour, also while another guide is at its position. Moving a guide onto another
//! one and away again, with Edit Selected Guides or by dragging, leaves both colours as they were; so do saving,
//! reopening, Undo, image rotation and guide layouts.

use std::sync::Arc;

use photocraft_doc::{GuideColor, Guides};
use serde_json::{Value, json};

use crate::Session;

const CYAN: [u8; 3] = [0x4a, 0xff, 0xff];
const LIGHT_RED: [u8; 3] = [0xff, 0x33, 0x33];
const GREEN: [u8; 3] = [0x33, 0xff, 0x33];

/// A 1000 × 600 document with vertical guides at 200 (`first`) and 500 (`second`), in that order.
fn session(first: &str, second: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 600})).unwrap();
    s.execute("view.newGuide", json!({"orientation": "vertical", "position": 200, "color": first})).unwrap();
    s.execute("view.newGuide", json!({"orientation": "vertical", "position": 500, "color": second})).unwrap();
    s
}

fn guides(s: &Session) -> Guides {
    s.active().unwrap().doc.guides.clone()
}

/// Each vertical guide's position and own colour, in list order.
fn vertical(s: &Session) -> Vec<(f64, Option<[u8; 3]>)> {
    let g = guides(s);
    g.vertical.iter().copied().zip(g.colors_of(true)).collect()
}

fn edit(s: &mut Session, index: usize, position: f64) {
    s.execute("view.editGuide", json!({"orientation": "vertical", "index": index, "position": position})).unwrap();
}

fn drag(s: &mut Session, index: usize, position: f64) {
    s.execute("view.moveGuide", json!({"orientation": "vertical", "index": index, "position": position})).unwrap();
}

#[test]
fn edit_selected_guides_onto_another_guide_and_away_keeps_both_colours() {
    let mut s = session("cyan", "lightRed");
    edit(&mut s, 1, 200.0);
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (200.0, Some(LIGHT_RED))], "two guides at 200, each in its colour");
    edit(&mut s, 1, 700.0);
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (700.0, Some(LIGHT_RED))]);
}

#[test]
fn a_guide_moved_onto_an_earlier_one_does_not_take_its_colour_away() {
    // The other way round: the guide at 200 is light red and the cyan one comes onto it.
    let mut s = session("lightRed", "cyan");
    edit(&mut s, 1, 200.0);
    edit(&mut s, 1, 500.0);
    assert_eq!(vertical(&s), vec![(200.0, Some(LIGHT_RED)), (500.0, Some(CYAN))]);
    // The first guide of the list onto the second one's place and back.
    edit(&mut s, 0, 500.0);
    assert_eq!(vertical(&s), vec![(500.0, Some(LIGHT_RED)), (500.0, Some(CYAN))]);
    edit(&mut s, 0, 200.0);
    assert_eq!(vertical(&s), vec![(200.0, Some(LIGHT_RED)), (500.0, Some(CYAN))]);
}

#[test]
fn dragging_a_guide_onto_another_and_away_keeps_both_colours() {
    let mut s = session("cyan", "lightRed");
    drag(&mut s, 1, 200.0);
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (200.0, Some(LIGHT_RED))]);
    drag(&mut s, 1, 700.0);
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (700.0, Some(LIGHT_RED))]);
    drag(&mut s, 0, 700.0);
    drag(&mut s, 0, 100.0);
    assert_eq!(vertical(&s), vec![(100.0, Some(CYAN)), (700.0, Some(LIGHT_RED))]);
}

#[test]
fn turning_a_guide_onto_another_keeps_both_colours() {
    let mut s = session("cyan", "lightRed");
    s.execute("view.newGuide", json!({"orientation": "horizontal", "position": 200, "color": "green"})).unwrap();
    // The light red guide turns into a horizontal one at 200, where the green one is.
    s.execute("view.moveGuide", json!({"orientation": "vertical", "index": 1, "toOrientation": "horizontal", "position": 200})).unwrap();
    let g = guides(&s);
    assert_eq!((g.horizontal.clone(), g.colors_of(false)), (vec![200.0, 200.0], vec![Some(GREEN), Some(LIGHT_RED)]));
    s.execute("view.editGuide", json!({"orientation": "horizontal", "index": 1, "newOrientation": "vertical", "position": 700})).unwrap();
    let g = guides(&s);
    assert_eq!((g.horizontal.clone(), g.colors_of(false)), (vec![200.0], vec![Some(GREEN)]));
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (700.0, Some(LIGHT_RED))]);
}

#[test]
fn changing_one_guides_colour_leaves_a_guide_at_the_same_place_alone() {
    let mut s = session("cyan", "lightRed");
    edit(&mut s, 1, 200.0);
    s.execute("view.editGuide", json!({"orientation": "vertical", "index": 1, "color": "green"})).unwrap();
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (200.0, Some(GREEN))]);
    s.execute("view.editGuide", json!({"orientation": "vertical", "index": 0, "color": "lightRed"})).unwrap();
    assert_eq!(vertical(&s), vec![(200.0, Some(LIGHT_RED)), (200.0, Some(GREEN))]);
}

#[test]
fn a_new_guide_on_another_one_has_its_own_colour() {
    let mut s = session("lightRed", "cyan");
    s.execute("view.newGuide", json!({"orientation": "vertical", "position": 200})).unwrap();
    s.execute("view.newGuide", json!({"orientation": "vertical", "position": 500, "color": "green"})).unwrap();
    assert_eq!(vertical(&s), vec![(200.0, Some(LIGHT_RED)), (500.0, Some(CYAN)), (200.0, Some(CYAN)), (500.0, Some(GREEN))]);
}

#[test]
fn deleting_one_of_two_guides_at_one_place_leaves_the_other_its_colour() {
    for (delete, left) in [(0, LIGHT_RED), (1, CYAN)] {
        let mut s = session("cyan", "lightRed");
        drag(&mut s, 1, 200.0);
        s.execute("view.deleteGuide", json!({"orientation": "vertical", "index": delete})).unwrap();
        assert_eq!(vertical(&s), vec![(200.0, Some(left))], "deleting guide {delete}");
    }
}

#[test]
fn undo_and_redo_of_such_a_move_restore_both_colours() {
    let mut s = session("cyan", "lightRed");
    edit(&mut s, 1, 200.0);
    edit(&mut s, 1, 700.0);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Edit Selected Guides"), "one step per OK");
    s.undo();
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (200.0, Some(LIGHT_RED))]);
    s.undo();
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (500.0, Some(LIGHT_RED))]);
    s.redo();
    s.redo();
    assert_eq!(vertical(&s), vec![(200.0, Some(CYAN)), (700.0, Some(LIGHT_RED))]);
}

#[test]
fn two_guides_at_one_place_keep_their_colours_through_a_pcraft_save() {
    let mut s = session("cyan", "lightRed");
    edit(&mut s, 1, 200.0);
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    let back = photocraft_format::load_from_bytes(&bytes).unwrap();
    let g = &back.guides;
    assert_eq!((g.vertical.clone(), g.colors_of(true)), (vec![200.0, 200.0], vec![Some(CYAN), Some(LIGHT_RED)]));
}

/// Image resource 1092 for vertical guides: (position in px, colour).
fn guides_v2(guides: &[(i32, [u8; 3])]) -> Vec<u8> {
    let mut v = Vec::new();
    for n in [2u32, 576, 576, guides.len() as u32] {
        v.extend_from_slice(&n.to_be_bytes());
    }
    for (px, rgb) in guides {
        v.extend_from_slice(&(px * 32).to_be_bytes());
        v.extend_from_slice(&[0, 0]);
        v.extend_from_slice(rgb);
    }
    v
}

#[test]
fn a_layered_psd_with_two_guides_at_one_place_opens_with_both_colours() {
    let mut s = session("cyan", "lightRed");
    edit(&mut s, 1, 200.0);
    s.execute("layer.new.layer", json!({})).unwrap();
    let mut doc = (*s.active().unwrap().doc).clone();
    // As Photoshop stores them: both guides in 1032, and 1092 with each one's colour (the default cyan as the preference).
    let v2 = guides_v2(&[(200, CYAN), (200, LIGHT_RED)]);
    doc.metadata.psd_resources.push((photocraft_io::guides_map::GUIDES_V2, String::new(), Arc::new(v2)));
    let out = photocraft_io::export(&doc, "x.psd", &photocraft_io::ExportOptions::default()).unwrap();
    let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
    assert!(back.layers.len() > 1, "a layered file");
    let g = &back.guides;
    assert_eq!(g.vertical, vec![200.0, 200.0]);
    assert_eq!(g.colors_of(true), vec![None, Some(LIGHT_RED)], "Photoshop's default colour follows the preference");
    // The other order too: the coloured guide first.
    let mut doc = (*s.active().unwrap().doc).clone();
    doc.metadata.psd_resources.push((photocraft_io::guides_map::GUIDES_V2, String::new(), Arc::new(guides_v2(&[(200, LIGHT_RED), (200, GREEN)]))));
    let mut colors = doc.guides.colors_of(true);
    colors[0] = Some(LIGHT_RED);
    colors[1] = Some(GREEN);
    doc.guides.set_colors_of(true, &colors);
    let out = photocraft_io::export(&doc, "x.psd", &photocraft_io::ExportOptions::default()).unwrap();
    let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
    assert_eq!(back.guides.colors_of(true), vec![Some(LIGHT_RED), Some(GREEN)]);
}

#[test]
fn image_rotation_and_guide_layouts_keep_each_guides_colour() {
    let mut s = session("cyan", "lightRed");
    edit(&mut s, 1, 200.0);
    s.execute("image.imageRotation.90cw", json!({})).unwrap();
    let g = guides(&s);
    assert_eq!(g.vertical, Vec::<f64>::new());
    assert_eq!(g.horizontal.len(), 2);
    assert_eq!(g.horizontal[0], g.horizontal[1]);
    assert_eq!(g.colors_of(false), vec![Some(CYAN), Some(LIGHT_RED)]);
    s.undo();
    s.execute("image.imageRotation.flipCanvasHorizontal", json!({})).unwrap();
    assert_eq!(vertical(&s), vec![(800.0, Some(CYAN)), (800.0, Some(LIGHT_RED))]);
    s.undo();
    s.execute("view.newGuideLayout", json!({"columns": 2, "color": "green"})).unwrap();
    let v = vertical(&s);
    assert_eq!(&v[..2], &[(200.0, Some(CYAN)), (200.0, Some(LIGHT_RED))], "the layout leaves the guides there alone");
    assert!(v.len() > 2 && v[2..].iter().all(|(_, rgb)| *rgb == Some(GREEN)), "{v:?}");
}

#[test]
fn clearing_guides_never_hands_a_colour_to_another_guide() {
    let mut s = session("cyan", "lightRed");
    edit(&mut s, 1, 200.0);
    s.execute("view.newGuide", json!({"orientation": "vertical", "position": 900, "color": "green"})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [100, 0, 300, 600]})).unwrap();
    s.execute("view.clearSelectedArtboardGuides", json!({})).unwrap();
    assert_eq!(vertical(&s), vec![(900.0, Some(GREEN))]);
    s.execute("view.newGuide", json!({"orientation": "vertical", "position": 200})).unwrap();
    assert_eq!(vertical(&s), vec![(900.0, Some(GREEN)), (200.0, Some(CYAN))], "a new guide where the cleared ones were has the preference colour");
}

#[test]
fn older_files_keep_their_guide_colours() {
    // A colour entry as files store it from before guides at one place could differ: no `nth`.
    let old: Value = json!({"horizontal": [], "vertical": [200.0, 500.0], "colors": [{"vertical": true, "position": 500.0, "rgb": [255, 51, 51]}]});
    let g: Guides = serde_json::from_value(old).unwrap();
    assert_eq!(g.colors_of(true), vec![None, Some(LIGHT_RED)]);
    assert_eq!(g.colors, vec![GuideColor { vertical: true, position: 500.0, rgb: LIGHT_RED, nth: 0 }]);
    // And the first guide at a place is still written that way.
    assert_eq!(serde_json::to_value(&g).unwrap()["colors"][0].get("nth"), None);
    // Saved and reopened as .pcraft, a document without coincident guides reads the same.
    let mut s = session("cyan", "lightRed");
    s.edit("guides", |doc, _| {
        doc.guides = g.clone();
        Ok(())
    })
    .unwrap();
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    assert_eq!(photocraft_format::load_from_bytes(&bytes).unwrap().guides, g);
}
