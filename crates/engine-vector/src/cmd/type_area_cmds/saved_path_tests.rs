//! `type.fillPath` inside a saved path from the Paths panel (`"path":name`, #12704).

use super::*;
use photocraft_doc::vector::{NamedPath, Subpath};
use photocraft_doc::{LayerId, TextLayer};

fn text(s: &Session, id: LayerId) -> &TextLayer {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        c => panic!("not text: {}", c.kind_name()),
    }
}

#[test]
fn fill_path_wraps_text_inside_a_saved_path() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s.edit("path", |doc, _| {
        let square = Subpath::polygon(&[(50.0, 50.0), (250.0, 50.0), (250.0, 200.0), (50.0, 200.0)]);
        doc.paths.push(NamedPath { name: "Path 1".into(), path: Path::new(vec![square]), ..Default::default() });
        Ok(())
    })
    .unwrap();
    let r = s.execute("type.create", json!({"x": 100, "y": 100, "text": "Words inside a saved path", "size": 14, "color": "#000000"})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    assert!(s.execute("type.fillPath", json!({"path": "Missing"})).is_err());
    assert!(matches!(text(&s, id).shape, TextShape::Point));
    let steps = s.active().unwrap().history.entries().len();
    s.execute("type.fillPath", json!({"path": "Path 1"})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
    assert!(matches!(text(&s, id).shape, TextShape::Area { .. }));
    let ink = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds();
    assert!(ink.x0 >= 49 && ink.x1 <= 251 && ink.y0 >= 49 && ink.y1 <= 201, "{ink:?}");
}
