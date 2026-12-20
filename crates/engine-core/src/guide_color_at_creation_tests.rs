use photocraft_doc::Guides;
use serde_json::json;

use crate::Session;

const RED: [u8; 3] = [0xff, 0x4a, 0x4a];
const GREEN: [u8; 3] = [0x4a, 0xff, 0x4a];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    s
}

fn guide_color(s: &mut Session, hex: &str) {
    s.execute("prefs.set", json!({"path": "guidesGridAndSlices.guideColor", "value": hex})).unwrap();
}

fn vertical(s: &mut Session, position: f64) {
    s.execute("view.newGuide", json!({"orientation": "vertical", "position": position})).unwrap();
}

fn guides(s: &Session) -> &Guides {
    &s.active().unwrap().doc.guides
}

#[test]
fn new_guides_capture_the_current_colour_and_keep_it_through_history_and_native_save() {
    let mut s = session();
    // A guide loaded from an older document without any entry in the colour table.
    s.edit("Legacy fixture", |doc, _| {
        doc.guides.horizontal.push(100.0);
        Ok(())
    })
    .unwrap();

    guide_color(&mut s, "#ff4a4a");
    vertical(&mut s, 300.0);
    guide_color(&mut s, "#4aff4a");
    vertical(&mut s, 350.0);
    assert_eq!(guides(&s).color(true, 300.0), Some(RED));
    assert_eq!(guides(&s).color(true, 350.0), Some(GREEN));

    assert!(s.undo());
    assert_eq!(guides(&s).color(true, 350.0), None);
    assert_eq!(guides(&s).color(true, 300.0), Some(RED));
    assert!(s.redo());
    assert_eq!(guides(&s).color(true, 350.0), Some(GREEN));

    let doc = &s.active().unwrap().doc;
    let bytes = photocraft_format::save_to_bytes(doc, &photocraft_format::SaveOptions::default()).unwrap();
    let reopened = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert_eq!(reopened.guides, doc.guides);
    assert_eq!(reopened.guides.horizontal, [100.0]);
    assert_eq!(reopened.guides.color(false, 100.0), None);
}

#[test]
fn layouts_and_shapes_capture_colours_without_recolouring_existing_guides() {
    let mut s = session();
    guide_color(&mut s, "#ff4a4a");
    vertical(&mut s, 0.0);
    vertical(&mut s, 100.0);

    guide_color(&mut s, "#4aff4a");
    vertical(&mut s, 100.0);
    s.execute("view.newGuideLayout", json!({"columns": 1})).unwrap();
    assert_eq!(guides(&s).color(true, 0.0), Some(RED));
    assert_eq!(guides(&s).color(true, 800.0), Some(GREEN));

    s.execute("shape.create", json!({"kind": "rect", "rect": [100, 200, 40, 60]})).unwrap();
    s.execute("view.newGuidesFromShape", json!({})).unwrap();
    assert_eq!(guides(&s).color(true, 100.0), Some(RED));
    assert_eq!(guides(&s).color(true, 120.0), Some(GREEN));
    assert_eq!(guides(&s).color(false, 230.0), Some(GREEN));

    s.execute("view.newGuideLayout", json!({"columns": 1, "clearExisting": true, "color": "#123456"})).unwrap();
    assert_eq!(guides(&s).color(true, 0.0), Some([0x12, 0x34, 0x56]));
    assert_eq!(guides(&s).color(true, 100.0), None);
    vertical(&mut s, 50.0);
    assert_eq!(guides(&s).color(true, 50.0), Some(GREEN));
}
