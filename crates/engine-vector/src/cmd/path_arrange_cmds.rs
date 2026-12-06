//! Stacking order of path components: the Path Selection tool's Path Arrangement buttons
//! (Bring to Front / Bring Forward / Send Backward / Send to Back) reorder the components of a
//! shape layer's path, a vector mask, the work path or a saved path. `path.arrange` moves the
//! addressed components in one undoable step; a multi-selection keeps its internal order and
//! swaps as a group with the next unselected component. A component is the unit that moves: the
//! subpaths a "join" continues stay with their component, so no component is split.

use photocraft_doc::{Path, PathOp, Subpath};
use serde_json::Value;

use crate::commands::CommandSpec;
use crate::vector_cmds::{bad, has_doc, leak};
use crate::{Result, Session};

/// `by` and its history-step label, as the options-bar buttons name them.
fn by_and_label(p: &Value) -> Result<(&'static str, &'static str)> {
    const CMD: &str = "path.arrange";
    match p.get("by").and_then(Value::as_str) {
        Some("front") => Ok(("front", "Bring to Front")),
        Some("forward") => Ok(("forward", "Bring Forward")),
        Some("backward") => Ok(("backward", "Send Backward")),
        Some("back") => Ok(("back", "Send to Back")),
        _ => Err(bad(CMD, "`by` must be \"front\" | \"forward\" | \"backward\" | \"back\"")),
    }
}

/// `p`'s `subpaths` param: a non-empty list of distinct indices addressing `path`.
fn subpath_indices(cmd: &str, p: &Value, path: &Path) -> Result<Vec<usize>> {
    let list = p.get("subpaths").and_then(Value::as_array).filter(|a| !a.is_empty()).ok_or_else(|| bad(cmd, "`subpaths` must list subpath indices"))?;
    let mut out: Vec<usize> = Vec::with_capacity(list.len());
    for v in list {
        let i = v.as_u64().and_then(|u| usize::try_from(u).ok()).ok_or_else(|| bad(cmd, "each `subpaths` entry is a subpath index"))?;
        if path.subpaths.get(i).is_none() {
            return Err(bad(cmd, format!("no subpath {i}")));
        }
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// The components the addressed subpaths belong to: a component is the unit that moves, so the
/// subpaths a "join" continues stay with their component and no component is split.
fn selected_components(path: &Path, sel: &[usize]) -> Vec<usize> {
    path.components().iter().enumerate().filter(|(_, range)| sel.iter().any(|&i| range.contains(&i))).map(|(i, _)| i).collect()
}

/// Moves the components the selection addresses so the group keeps its relative order and lands
/// where `by` dictates: `front`/`back` to the end/start, `forward`/`backward` swap it with the
/// next unselected component. The components move as whole units, so a component of several
/// subpaths is never split. Errors without touching the path when the group already sits at that
/// boundary.
fn arrange(path: &mut Path, sel: &[usize], by: &str) -> Result<()> {
    const CMD: &str = "path.arrange";
    let components = path.components();
    let chosen = selected_components(path, sel);
    let (Some(&first), Some(&last)) = (chosen.first(), chosen.last()) else {
        return Err(bad(CMD, "no components to arrange"));
    };
    let others: Vec<usize> = (0..components.len()).filter(|c| !chosen.contains(c)).collect();
    // The components in their new order.
    let order: Vec<usize> = match by {
        "front" => {
            // The group already ends the path: nothing would move.
            if others.iter().all(|&c| c < first) {
                return Err(bad(CMD, "the components can't move further"));
            }
            others.iter().chain(chosen.iter()).copied().collect()
        }
        "back" => {
            // The group already begins the path: nothing would move.
            if others.iter().all(|&c| c > last) {
                return Err(bad(CMD, "the components can't move further"));
            }
            chosen.iter().chain(others.iter()).copied().collect()
        }
        "forward" => {
            // The next unselected component after the group: the group moves behind it.
            let Some(&anchor) = others.iter().find(|&&c| c > last) else {
                return Err(bad(CMD, "the components can't move further"));
            };
            let mut order: Vec<usize> = others.to_vec();
            let at = order.iter().position(|&c| c == anchor).unwrap_or_default();
            order.splice(at + 1..at + 1, chosen.iter().copied());
            order
        }
        "backward" => {
            // The unselected component before the group: the group moves in front of it.
            let Some(&anchor) = others.iter().rev().find(|&&c| c < first) else {
                return Err(bad(CMD, "the components can't move further"));
            };
            let mut order: Vec<usize> = others.to_vec();
            let at = order.iter().position(|&c| c == anchor).unwrap_or_default();
            order.splice(at..at, chosen.iter().copied());
            order
        }
        _ => return Err(bad(CMD, "unknown `by`")),
    };
    // A "join" as the path's first subpath continues no component: it is drawn as a "combine"
    // anyway. When it leaves the first place, it would join its new predecessor, so it keeps
    // the "combine" it always had — the rendering stays the same and its component stays whole.
    if order.first() != Some(&0) && path.subpaths[0].op == PathOp::Join {
        path.subpaths[0].op = PathOp::Combine;
    }
    // The components in their new order, each with the subpaths it holds.
    let mut subpaths: Vec<Subpath> = Vec::with_capacity(path.subpaths.len());
    for c in order {
        subpaths.extend_from_slice(&path.subpaths[components[c].clone()]);
    }
    path.subpaths = subpaths;
    Ok(())
}

/// Edit › Arrange: move the addressed components within the addressed path, in one undoable
/// step. The history label names the direction.
fn path_arrange(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.arrange";
    let (by, label) = by_and_label(p)?;
    crate::path_edit_cmds::edit_path(s, CMD, p, label, |path| {
        let sel = subpath_indices(CMD, p, path).map_err(|e| e.to_string())?;
        arrange(path, &sel, by).map_err(|e| e.to_string())
    })
}

/// The command's spec: `path.arrange` with its params, and a document as the rule.
pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "path.arrange",
        label: "Arrange Path Components",
        menu: &[],
        shortcut: None,
        params: leak(
            r#"{"name":"work"|"layer"|saved-name="work","layer":id? (with "layer": the layer's shape path or vector mask),"typePath":bool=false (with "layer": the Type Path even when the type layer has a vector mask),"subpaths":[i,…],"by":"front"|"forward"|"backward"|"back"} → {name,path} (the addressed components move as a group, keeping their order; a component is never split; an error at the boundary leaves the path untouched)"#.to_string(),
        ),
        enabled: has_doc,
        run: path_arrange,
        journal: true,
    }]
}

#[cfg(test)]
mod tests {
    use photocraft_doc::LayerContent;
    use serde_json::json;

    use crate::Session;

    /// A session with one empty document.
    fn session() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
        s
    }

    /// A shape layer with two disjoint rectangles (subpath 0 at 20..60, subpath 1 at 100..140).
    fn two_rects(s: &mut Session) -> u64 {
        let id = s.execute("shape.create", json!({"kind": "rect", "rect": [20, 20, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        let two = json!({"subpaths": [
            {"closed": true, "knots": [k(20.0, 20.0), k(60.0, 20.0), k(60.0, 60.0), k(20.0, 60.0)]},
            {"closed": true, "knots": [k(100.0, 20.0), k(140.0, 20.0), k(140.0, 60.0), k(100.0, 60.0)]},
        ]});
        s.execute("shape.edit", json!({"layer": id, "path": two})).unwrap();
        id
    }

    /// A saved path with two disjoint rectangles.
    fn two_rects_saved(s: &mut Session) {
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        s.execute(
            "path.set",
            json!({"name": "Sister", "path": {"subpaths": [
                {"closed": true, "knots": [k(20.0, 20.0), k(60.0, 20.0), k(60.0, 60.0), k(20.0, 60.0)]},
                {"closed": true, "knots": [k(100.0, 20.0), k(140.0, 20.0), k(140.0, 60.0), k(100.0, 60.0)]},
            ]}}),
        )
        .unwrap();
    }

    /// A saved path with three disjoint rectangles: three components.
    fn three_rects_saved(s: &mut Session) {
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        s.execute(
            "path.set",
            json!({"name": "Sister", "path": {"subpaths": [
                {"closed": true, "knots": [k(10.0, 10.0), k(50.0, 10.0), k(50.0, 50.0), k(10.0, 50.0)]},
                {"closed": true, "knots": [k(60.0, 60.0), k(90.0, 60.0), k(90.0, 90.0), k(60.0, 90.0)]},
                {"closed": true, "knots": [k(100.0, 100.0), k(130.0, 100.0), k(130.0, 130.0), k(100.0, 130.0)]},
            ]}}),
        )
        .unwrap();
    }

    /// A saved path whose second component has two subpaths: the second one is a "join" that
    /// continues the first, so the component is filled together with it.
    fn joined_rects_saved(s: &mut Session) {
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        s.execute(
            "path.set",
            json!({"name": "Sister", "path": {"subpaths": [
                {"closed": true, "knots": [k(10.0, 10.0), k(50.0, 10.0), k(50.0, 50.0), k(10.0, 50.0)]},
                {"closed": true, "knots": [k(60.0, 60.0), k(90.0, 60.0), k(90.0, 90.0), k(60.0, 90.0)]},
                {"closed": true, "op": "join", "knots": [k(65.0, 65.0), k(70.0, 65.0), k(70.0, 70.0), k(65.0, 70.0)]},
                {"closed": true, "knots": [k(100.0, 100.0), k(130.0, 100.0), k(130.0, 130.0), k(100.0, 130.0)]},
            ]}}),
        )
        .unwrap();
    }

    /// The saved path's subpath anchors, in their new order.
    fn saved_anchors(s: &Session) -> Vec<photocraft_geom::Point> {
        let path = &s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap().path;
        path.subpaths.iter().map(|sp| sp.knots[0].anchor).collect()
    }

    fn anchor0(s: &Session, layer: Option<u64>, name: &str) -> [photocraft_geom::Point; 2] {
        let doc = &s.active().unwrap().doc;
        let path = match layer {
            Some(id) => {
                let l = doc.layer(photocraft_doc::LayerId(id)).unwrap();
                let LayerContent::Shape(sh) = &l.content else { panic!("not a shape") };
                sh.path.clone()
            }
            None => doc.paths.iter().find(|q| q.name == name).unwrap().path.clone(),
        };
        [path.subpaths[0].knots[0].anchor, path.subpaths[1].knots[0].anchor]
    }

    #[test]
    /// Bring Forward and Send Backward swap a component with its neighbour.
    fn bring_forward_and_send_backward_swap_single_components() {
        let mut s = session();
        let id = two_rects(&mut s);
        let base = anchor0(&s, Some(id), "");
        // [0, 1] → forward(subpaths [0]) → [1, 0]
        let r = s.execute("path.arrange", json!({"name": "layer", "layer": id, "subpaths": [0], "by": "forward"})).unwrap();
        assert_eq!(r["name"], json!("layer"));
        assert_eq!(anchor0(&s, Some(id), ""), [photocraft_geom::Point::new(100.0, 20.0), photocraft_geom::Point::new(20.0, 20.0)]);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Bring Forward"));
        assert!(s.undo());
        assert_eq!(anchor0(&s, Some(id), ""), base, "undo restores the order");
        // [0, 1] → backward(subpaths [1]) → [1, 0]
        s.execute("path.arrange", json!({"name": "layer", "layer": id, "subpaths": [1], "by": "backward"})).unwrap();
        assert_eq!(anchor0(&s, Some(id), ""), [photocraft_geom::Point::new(100.0, 20.0), photocraft_geom::Point::new(20.0, 20.0)]);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Send Backward"));
    }

    #[test]
    /// Bring to Front and Send to Back move a component to the ends of the path.
    fn front_and_back_move_to_the_ends() {
        let mut s = session();
        let id = two_rects(&mut s);
        s.execute("path.arrange", json!({"name": "layer", "layer": id, "subpaths": [0], "by": "front"})).unwrap();
        assert_eq!(anchor0(&s, Some(id), "")[0], photocraft_geom::Point::new(100.0, 20.0), "subpath 0 is last now");
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Bring to Front"));
        s.execute("path.arrange", json!({"name": "layer", "layer": id, "subpaths": [1], "by": "back"})).unwrap();
        assert_eq!(
            anchor0(&s, Some(id), ""),
            [photocraft_geom::Point::new(20.0, 20.0), photocraft_geom::Point::new(100.0, 20.0)],
            "back: subpath 1 is first now"
        );
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Send to Back"));
    }

    #[test]
    /// A multi-selection keeps its internal order and swaps as a group.
    fn a_group_keeps_its_order_and_swaps_as_one() {
        let mut s = session();
        let id = two_rects(&mut s);
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        s.execute(
            "shape.edit",
            json!({"layer": id, "path": {"subpaths": [
                {"closed": true, "knots": [k(160.0, 20.0), k(180.0, 20.0), k(180.0, 40.0), k(160.0, 40.0)]},
                {"closed": true, "knots": [k(20.0, 20.0), k(60.0, 20.0), k(60.0, 60.0), k(20.0, 60.0)]},
                {"closed": true, "knots": [k(100.0, 20.0), k(140.0, 20.0), k(140.0, 60.0), k(100.0, 60.0)]},
            ]}}),
        )
        .unwrap();
        // The group {0, 1} swaps with subpath 2 as one, keeping its internal order: [2, 0, 1].
        s.execute("path.arrange", json!({"name": "layer", "layer": id, "subpaths": [0, 1], "by": "forward"})).unwrap();
        let l = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap();
        let LayerContent::Shape(sh) = &l.content else { panic!("not a shape") };
        let anchors: Vec<_> = sh.path.subpaths.iter().map(|sp| sp.knots[0].anchor).collect();
        assert_eq!(
            anchors,
            [photocraft_geom::Point::new(100.0, 20.0), photocraft_geom::Point::new(160.0, 20.0), photocraft_geom::Point::new(20.0, 20.0),],
            "the group swapped with subpath 2, its order kept"
        );
    }

    #[test]
    /// The command addresses the work path and a saved path by name, as the path commands do.
    fn arrange_works_on_saved_and_work_paths_by_name() {
        let mut s = session();
        two_rects_saved(&mut s);
        s.execute("path.arrange", json!({"name": "Sister", "subpaths": [0], "by": "front"})).unwrap();
        assert_eq!(anchor0(&s, None, "Sister")[0], photocraft_geom::Point::new(100.0, 20.0));
        // The work path addresses the same way.
        s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[20, 20], [60, 20], [60, 60], [20, 60]]}, {"closed": true, "knots": [[100, 20], [140, 20], [140, 60], [100, 60]]}]}})).unwrap();
        s.execute("path.arrange", json!({"name": "work", "subpaths": [0], "by": "front"})).unwrap();
        let doc = &s.active().unwrap().doc;
        let work = doc.work_path.as_ref().unwrap();
        assert_eq!(work.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(100.0, 20.0));
    }

    #[test]
    /// At the boundary, and with bad params, the command fails and leaves the path alone.
    fn boundary_and_bad_params_fail_without_touching_the_path() {
        let mut s = session();
        let id = two_rects(&mut s);
        let before = anchor0(&s, Some(id), "");
        let steps = s.active().unwrap().history.past_len();
        for params in [
            json!({"name": "layer", "layer": id, "subpaths": [1], "by": "forward"}),
            json!({"name": "layer", "layer": id, "subpaths": [0], "by": "backward"}),
            // The front-most component is already at the front, the back-most already at the back.
            json!({"name": "layer", "layer": id, "subpaths": [1], "by": "front"}),
            json!({"name": "layer", "layer": id, "subpaths": [0], "by": "back"}),
            json!({"name": "layer", "layer": id, "subpaths": [9], "by": "front"}),
            json!({"name": "layer", "layer": id, "subpaths": [], "by": "front"}),
            json!({"name": "layer", "layer": id, "subpaths": [0], "by": "sideways"}),
        ] {
            assert!(s.execute("path.arrange", params).is_err());
        }
        assert_eq!(anchor0(&s, Some(id), ""), before, "a refused arrange leaves the path alone");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "no history step for a refused arrange");
    }

    #[test]
    /// A component of several subpaths moves as a whole: the group swaps with the next
    /// component, not with the next subpath, so the "join" stays with the component it continues.
    fn a_component_of_several_subpaths_moves_whole() {
        let mut s = session();
        joined_rects_saved(&mut s);
        s.execute("path.arrange", json!({"name": "Sister", "subpaths": [0], "by": "forward"})).unwrap();
        assert_eq!(
            saved_anchors(&s),
            [
                photocraft_geom::Point::new(60.0, 60.0),
                photocraft_geom::Point::new(65.0, 65.0),
                photocraft_geom::Point::new(10.0, 10.0),
                photocraft_geom::Point::new(100.0, 100.0),
            ],
            "the group moved behind the whole component, not into it"
        );
        let path = &s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap().path;
        assert_eq!(path.components(), vec![0..2, 2..3, 3..4], "the join stayed with its component");
    }

    #[test]
    /// A "join" as the path's first subpath continues no component. Moving it must not make it
    /// join its new predecessor: it keeps the "combine" it was drawn with.
    fn a_leading_join_does_not_join_its_new_neighbour() {
        let mut s = session();
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        s.execute(
            "path.set",
            json!({"name": "Sister", "path": {"subpaths": [
                {"closed": true, "op": "join", "knots": [k(10.0, 10.0), k(50.0, 10.0), k(50.0, 50.0), k(10.0, 50.0)]},
                {"closed": true, "knots": [k(60.0, 60.0), k(90.0, 60.0), k(90.0, 90.0), k(60.0, 90.0)]},
            ]}}),
        )
        .unwrap();
        s.execute("path.arrange", json!({"name": "Sister", "subpaths": [0], "by": "front"})).unwrap();
        let path = &s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap().path;
        assert_eq!(path.components(), vec![0..1, 1..2], "the moved subpath is its own component again");
    }

    #[test]
    /// A selection that is not contiguous moves as a group: the unselected component between the
    /// selected ones keeps its place.
    fn a_disjoint_selection_moves_as_a_group() {
        let mut s = session();
        three_rects_saved(&mut s);
        s.execute("path.arrange", json!({"name": "Sister", "subpaths": [0, 2], "by": "front"})).unwrap();
        assert_eq!(
            saved_anchors(&s),
            [photocraft_geom::Point::new(60.0, 60.0), photocraft_geom::Point::new(10.0, 10.0), photocraft_geom::Point::new(100.0, 100.0),],
            "the group moved behind the component between them"
        );
    }

    #[test]
    /// A "join" as the path's first subpath continues no component. When another component moves
    /// in front of it, it must not join its new neighbour: it keeps the "combine" it was drawn
    /// with.
    fn a_leading_join_does_not_join_a_new_neighbour() {
        let mut s = session();
        let k = |x: f64, y: f64| json!({"anchor": [x, y]});
        s.execute(
            "path.set",
            json!({"name": "Sister", "path": {"subpaths": [
                {"closed": true, "op": "join", "knots": [k(10.0, 10.0), k(50.0, 10.0), k(50.0, 50.0), k(10.0, 50.0)]},
                {"closed": true, "knots": [k(60.0, 60.0), k(90.0, 60.0), k(90.0, 90.0), k(60.0, 90.0)]},
            ]}}),
        )
        .unwrap();
        // Sending the second component to the back puts it in front of the leading "join".
        s.execute("path.arrange", json!({"name": "Sister", "subpaths": [1], "by": "back"})).unwrap();
        let path = &s.active().unwrap().doc.paths.iter().find(|q| q.name == "Sister").unwrap().path;
        assert_eq!(path.components(), vec![0..1, 1..2], "the leading subpath is its own component again");
        assert_eq!(path.subpaths[1].op, photocraft_doc::PathOp::Combine, "the moved subpath keeps the combine it was drawn with");
    }

    #[test]
    /// The Path Selection tool sends "typePath":true for a selected Type Path. The command must
    /// accept the parameter instead of refusing it as unknown.
    fn the_type_path_parameter_is_accepted() {
        let mut s = session();
        two_rects_saved(&mut s);
        s.execute("path.arrange", json!({"name": "Sister", "typePath": true, "subpaths": [0], "by": "front"})).unwrap();
        assert_eq!(saved_anchors(&s)[0], photocraft_geom::Point::new(100.0, 20.0), "the component moved to the end");
    }
}
