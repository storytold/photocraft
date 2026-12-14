//! `type.attachToPath` on a saved path from the Paths panel (`"path":name`, #12704).

use super::*;
use photocraft_doc::vector::NamedPath;

fn session_with_saved_path() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    s.edit("path", |doc, _| {
        doc.paths.push(NamedPath { name: "Path 1".into(), path: Path::new(vec![Subpath::polyline(&[(150.0, 10.0), (150.0, 110.0)])]), ..Default::default() });
        Ok(())
    })
    .unwrap();
    let r = s.execute("type.create", json!({"x": 20, "y": 70, "text": "Saved", "size": 24, "color": "#000000"})).unwrap();
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

#[test]
fn type_attaches_to_a_saved_path_by_name_in_one_step() {
    let (mut s, id) = session_with_saved_path();
    let steps = s.active().unwrap().history.entries().len();
    s.execute("type.attachToPath", json!({"path": "Path 1", "start": 3})).unwrap();
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
    let Some(LayerContent::Text(t)) = s.active().unwrap().doc.layer(id).map(|l| &l.content) else { panic!("not a type layer") };
    let TextShape::Path { path, start, .. } = &t.shape else { panic!("not type on a path") };
    assert_eq!(*start, 3.0);
    assert_eq!(path.knots.len(), 2);
}

#[test]
fn a_bad_saved_path_reference_is_an_error() {
    let (mut s, _) = session_with_saved_path();
    for p in [json!({"path": "Nope"}), json!({"path": 7}), json!({"path": "Path 1", "shape": 1}), json!({"path": "Path 1", "subpath": 3})] {
        assert!(s.execute("type.attachToPath", p.clone()).is_err(), "{p}");
    }
    s.edit("path", |doc, _| {
        doc.paths.push(NamedPath { name: "Empty".into(), ..Default::default() });
        Ok(())
    })
    .unwrap();
    assert!(s.execute("type.attachToPath", json!({"path": "Empty"})).is_err());
}
