//! `path.transform` and `path.delete` with a `"paths"` list (#28380, #29911).

use serde_json::{Value, json};

use super::Session;

/// "A" at 0,0-100,100 and the work path at 300,0-400,100, both closed.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 400})).unwrap();
    for (name, x) in [("A", 0), ("work", 300)] {
        let knots = json!([[x, 0], [x + 100, 0], [x + 100, 100], [x, 100]]);
        s.execute("path.set", json!({"name": name, "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    }
    s
}

/// The x range of "A" and of the work path.
fn spans(s: &Session) -> [(i64, i64); 2] {
    let doc = &s.active().unwrap().doc;
    [&doc.paths[0].path, doc.work_path.as_ref().unwrap()].map(|p| {
        let (x0, _, x1, _) = p.control_bounds().unwrap();
        (x0.round() as i64, x1.round() as i64)
    })
}

/// Numbers pivot on the centre of all the paths, and a quad is framed by them all.
#[test]
fn listed_paths_move_about_their_common_bounds() {
    let halved = [(100, 150), (250, 300)];
    for how in [json!({"scaleX": 0.5}), json!({"quad": [[100, 0], [300, 0], [300, 100], [100, 100]]})] {
        let mut s = session();
        let mut p = json!({"paths": ["A", "work", "A"]});
        p.as_object_mut().unwrap().extend(how.as_object().unwrap().clone());
        s.execute("path.transform", p).unwrap();
        assert_eq!(spans(&s), halved, "{how}: a path listed twice moves once");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(spans(&s), [(0, 100), (300, 400)], "{how}: one step");
    }
}

/// A list that cannot be followed as a whole changes nothing.
#[test]
fn a_bad_list_is_refused_whole() {
    let bad: [Value; 6] = [
        json!({"paths": ["A", "gone"]}),
        json!({"paths": []}),
        json!({"paths": "A"}),
        json!({"paths": ["A", 3]}),
        json!({"paths": ["A"], "name": "work"}),
        json!({"paths": ["layer"]}),
    ];
    for list in bad {
        for command in ["path.transform", "path.delete"] {
            let mut s = session();
            let steps = s.active().unwrap().history.past_len();
            let mut p = list.clone();
            if command == "path.transform" {
                p["translateX"] = json!(10);
            }
            assert!(s.execute(command, p).is_err(), "{command} {list}");
            assert_eq!(spans(&s), [(0, 100), (300, 400)], "{command} {list}");
            assert_eq!(s.active().unwrap().history.past_len(), steps, "{command} {list}");
        }
    }
}

/// An imported saved path may be called like the work path. The list then means the saved one, with a work path or not.
#[test]
fn a_saved_path_named_like_the_work_path_is_the_one_listed() {
    for alias in ["WORK", "Work Path"] {
        for with_work in [true, false] {
            let start = || {
                let mut s = session();
                s.edit("Import", |doc, _| {
                    let mut imported = doc.paths[0].clone();
                    imported.name = alias.into();
                    doc.paths.push(imported);
                    if !with_work {
                        doc.work_path = None;
                    }
                    Ok(())
                })
                .unwrap();
                s
            };
            let list = json!(["A", alias]);
            let mut s = start();
            let before = s.active().unwrap().doc.clone();
            s.execute("path.transform", json!({"paths": list, "translateX": 10})).unwrap();
            let doc = &s.active().unwrap().doc;
            assert_eq!(doc.work_path, before.work_path, "{alias}: the work path stays");
            assert!(doc.paths.iter().zip(&before.paths).all(|(now, old)| now.path != old.path), "{alias}: both saved paths moved");
            let mut s = start();
            s.execute("path.delete", json!({"paths": list})).unwrap();
            let doc = &s.active().unwrap().doc;
            assert!(doc.paths.is_empty() && doc.work_path == before.work_path, "{alias}: only the listed paths are gone");
        }
    }
}

/// A refused list leaves a floating selection floating, and adds no step.
#[test]
fn a_refused_list_leaves_a_floating_selection_floating() {
    for (command, extra) in [("path.transform", json!({"translateX": 10})), ("path.delete", json!({}))] {
        let mut s = session();
        // The Background takes no float; an ordinary layer does.
        s.execute("layer.new.layerFromBackground", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        s.execute("select.float", json!({"dx": 5})).unwrap();
        assert!(s.active().unwrap().floating.is_some(), "{command}: setup floats");
        let past = s.active().unwrap().history.past_len();
        let mut p = json!({"paths": ["A", "gone"]});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        assert!(s.execute(command, p).is_err(), "{command}");
        let st = s.active().unwrap();
        assert!(st.floating.is_some(), "{command}: the piece still floats");
        assert_eq!(st.history.past_len(), past, "{command}");
    }
}

/// A saved path called like the work path that painting symmetry is taken from carries the symmetry with it when it is
/// listed, as it does on its own.
#[test]
fn a_listed_saved_path_named_like_the_work_path_carries_its_symmetry() {
    for alias in ["WORK", "Work Path"] {
        let mut s = session();
        s.execute("path.set", json!({"name": "Axis", "path": {"subpaths": [{"knots": [[30, 10], [30, 90]]}]}})).unwrap();
        // An imported path may be called like the work path.
        s.edit("Import", |doc, _| {
            doc.paths.iter_mut().find(|q| q.name == "Axis").unwrap().name = alias.into();
            Ok(())
        })
        .unwrap();
        s.execute("paint.symmetryFromPath", json!({"name": alias})).unwrap();
        let before = s.active().unwrap().symmetry.clone();
        s.execute("path.transform", json!({"paths": [alias], "angle": 90})).unwrap();
        assert_ne!(s.active().unwrap().symmetry, before, "{alias}: the symmetry moved with its path");
    }
}
