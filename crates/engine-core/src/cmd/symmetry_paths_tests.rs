//! #17376: every symmetry the symmetry menu chooses is a path "<Type> Symmetry N" in the Paths panel,
//! exactly one of them the active symmetry, with its own history state; Symmetry Off and Make Symmetry
//! Path are "Symmetry Path" states, and undo brings back the active symmetry before them.

use photocraft_paint::StrokePoint;
use serde_json::json;

use crate::Session;
use crate::symmetry_cmds::PaintingSymmetry;

/// An 800x600 document, the size the reference was measured on.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    s
}

/// The symmetry menu's choice of `mode`.
fn choose(s: &mut Session, mode: &str) {
    s.execute("paint.setSymmetry", json!({"mode": mode, "history": true})).unwrap();
}

/// The document's symmetry paths, top to bottom: name and whether it is the active one.
fn symmetry_paths(s: &Session) -> Vec<(String, bool)> {
    s.active().unwrap().doc.paths.iter().filter_map(|p| Some((p.name.clone(), p.symmetry.as_ref()?.active))).collect()
}

/// The newest history state's name.
fn last_step(s: &Session) -> String {
    s.active().unwrap().history.undo_label().unwrap_or_default().to_owned()
}

/// The mode of the symmetry in force, or "path:<source>" for a path symmetry.
fn in_force(s: &Session) -> Option<String> {
    match s.active().unwrap().symmetry.as_ref()? {
        PaintingSymmetry::Preset(p) => Some(p.mode.id().to_owned()),
        PaintingSymmetry::Path(axis) => Some(format!("path:{}", axis.source)),
    }
}

/// The ends of every subpath of the saved path `name`, each pair in either order.
fn axes(s: &Session, name: &str) -> Vec<[[f64; 2]; 2]> {
    let st = s.active().unwrap();
    let path = &st.doc.paths.iter().find(|p| p.name == name).unwrap().path;
    path.subpaths
        .iter()
        .map(|sub| {
            let (a, b) = (sub.knots.first().unwrap().anchor, sub.knots.last().unwrap().anchor);
            let mut ends = [[a.x, a.y], [b.x, b.y]];
            ends.sort_by(|p, q| p.partial_cmp(q).unwrap());
            ends
        })
        .collect()
}

/// A line's two ends.
type Line = [[f64; 2]; 2];

fn near(a: Line, b: Line) -> bool {
    a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-6)
}

#[test]
fn choosing_a_type_again_adds_the_next_numbered_path_and_makes_it_the_active_one() {
    let mut s = session();
    choose(&mut s, "vertical");
    assert_eq!(last_step(&s), "New Symmetry Path");
    choose(&mut s, "vertical");
    assert_eq!(symmetry_paths(&s), [("Vertical Symmetry 1".to_owned(), false), ("Vertical Symmetry 2".to_owned(), true)]);
    choose(&mut s, "dual");
    let paths = symmetry_paths(&s);
    assert_eq!(paths.last(), Some(&("Dual Axis Symmetry 1".to_owned(), true)), "each type counts on its own: {paths:?}");
    assert_eq!(paths.iter().filter(|(_, active)| *active).count(), 1, "exactly one symmetry path is active: {paths:?}");
}

#[test]
fn symmetry_paths_are_centred_and_span_three_quarters_of_the_canvas() {
    let mut s = session();
    let expected: [(&str, &str, &[Line]); 4] = [
        ("vertical", "Vertical Symmetry 1", &[[[400.0, 75.0], [400.0, 525.0]]]),
        ("horizontal", "Horizontal Symmetry 1", &[[[100.0, 300.0], [700.0, 300.0]]]),
        ("dual", "Dual Axis Symmetry 1", &[[[400.0, 75.0], [400.0, 525.0]], [[100.0, 300.0], [700.0, 300.0]]]),
        ("diagonal", "Diagonal Symmetry 1", &[[[100.0, 75.0], [700.0, 525.0]]]),
    ];
    for (mode, name, lines) in expected {
        choose(&mut s, mode);
        let got = axes(&s, name);
        assert!(got.len() == lines.len() && got.iter().zip(lines).all(|(a, b)| near(*a, *b)), "{mode}: {got:?}");
    }
}

#[test]
fn history_names_and_undo_bring_back_the_active_symmetry_before_them() {
    let mut s = session();
    s.execute("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"knots": [[100, 50], [150, 50], [200, 100]]}]}})).unwrap();
    choose(&mut s, "vertical");
    choose(&mut s, "horizontal");

    s.execute("paint.symmetryDisable", json!({})).unwrap();
    assert_eq!(last_step(&s), "Symmetry Path");
    assert_eq!(in_force(&s), None);
    assert!(symmetry_paths(&s).iter().all(|(_, active)| !active), "Symmetry Off leaves the paths, none active");
    assert!(s.undo());
    assert_eq!(in_force(&s).as_deref(), Some("horizontal"), "undo of Symmetry Off brings the symmetry back");
    assert_eq!(symmetry_paths(&s).last(), Some(&("Horizontal Symmetry 1".to_owned(), true)));

    // Make Symmetry Path on a plain path: it keeps its name and becomes the active symmetry.
    s.execute("paint.symmetryFromPath", json!({"name": "Path 1"})).unwrap();
    assert_eq!(last_step(&s), "Symmetry Path");
    assert_eq!(in_force(&s).as_deref(), Some("path:Path 1"));
    let paths = symmetry_paths(&s);
    assert!(paths.contains(&("Path 1".to_owned(), true)) && paths.iter().filter(|(_, active)| *active).count() == 1, "{paths:?}");

    // Making an older type's path active again mirrors across its axes as when it was chosen.
    s.execute("paint.symmetryFromPath", json!({"name": "Vertical Symmetry 1"})).unwrap();
    assert_eq!(in_force(&s).as_deref(), Some("vertical"));
    assert!(s.undo());
    assert_eq!(in_force(&s).as_deref(), Some("path:Path 1"), "undo brings the previous active symmetry back");
    assert!(symmetry_paths(&s).contains(&("Path 1".to_owned(), true)));

    // Deleting the active symmetry path is a Delete Path state and leaves symmetry off.
    s.execute("path.delete", json!({"name": "Path 1"})).unwrap();
    assert_eq!(last_step(&s), "Delete Path");
    assert_eq!(in_force(&s), None);

    // Undo back past both choices: no symmetry and no symmetry path.
    while s.active().unwrap().history.undo_label().is_some_and(|label| label != "Save Path") {
        assert!(s.undo());
    }
    assert_eq!(in_force(&s), None);
    assert!(symmetry_paths(&s).is_empty());
}

#[test]
fn deleting_the_active_type_path_turns_symmetry_off_and_undo_brings_it_back() {
    let mut s = session();
    choose(&mut s, "vertical");
    choose(&mut s, "horizontal");
    s.execute("path.delete", json!({"name": "Vertical Symmetry 1"})).unwrap();
    assert_eq!(in_force(&s).as_deref(), Some("horizontal"), "an inactive symmetry path goes without the symmetry");
    s.execute("path.delete", json!({"name": "Horizontal Symmetry 1"})).unwrap();
    assert_eq!(last_step(&s), "Delete Path");
    assert_eq!(in_force(&s), None, "deleting the active symmetry path leaves symmetry off");
    assert!(s.undo());
    assert_eq!(in_force(&s).as_deref(), Some("horizontal"));
    assert_eq!(symmetry_paths(&s), [("Horizontal Symmetry 1".to_owned(), true)]);
}

#[test]
fn strokes_mirror_across_the_whole_axis_beyond_the_drawn_path() {
    let mut s = session();
    choose(&mut s, "vertical");
    let st = s.active().unwrap();
    // Above the path's top end at y = 75.
    let mirrored = st.symmetry.as_ref().unwrap().reflected_passes(&[StrokePoint::new(300.0, 10.0, 1.0)]);
    let p = mirrored[0][0];
    assert!((p.x - 500.0).abs() < 1e-9 && (p.y - 10.0).abs() < 1e-9, "{p:?}");
}

#[test]
fn a_document_opens_with_the_symmetry_of_its_active_symmetry_path() {
    let mut s = session();
    choose(&mut s, "diagonal");
    choose(&mut s, "vertical");
    let doc = (*s.active().unwrap().doc).clone();
    let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
    let reopened = crate::DocState::new(photocraft_format::load_from_bytes(&bytes).unwrap(), None);
    assert_eq!(reopened.doc.paths.iter().filter(|p| p.symmetry.is_some()).count(), 2, "the symmetry paths survive saving");
    let point = [StrokePoint::new(130.0, 20.0, 1.0)];
    let mirror = |symmetry: Option<&PaintingSymmetry>| symmetry.map(|sym| sym.reflected_passes(&point)[0][0]);
    let (before, after) = (mirror(s.active().unwrap().symmetry.as_ref()).unwrap(), mirror(reopened.symmetry.as_ref()).expect("a symmetry is in force"));
    assert!((before.x - after.x).abs() < 1e-9 && (before.y - after.y).abs() < 1e-9, "the active one mirrors as before saving: {before:?} {after:?}");
    assert_eq!(reopened.symmetry.as_ref().and_then(PaintingSymmetry::preset).map(|p| p.mode.id()), Some("vertical"));
}
