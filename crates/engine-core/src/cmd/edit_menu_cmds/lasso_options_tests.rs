//! Content-Aware Fill uses the same lasso coverage for its preview and fill command.

use super::{CafPlan, content_aware_plan, json};

fn at(plan: &CafPlan, x: i32, y: i32) -> (f32, bool, bool) {
    assert!(plan.rect.contains(x, y));
    let at = (y - plan.rect.y0) as usize * plan.rect.width() as usize + (x - plan.rect.x0) as usize;
    (plan.cover[at], plan.hole[at], plan.source[at])
}

#[test]
fn lasso_edges_reach_the_fill_plan_and_stay_out_of_the_sampling_area() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 72, "height": 60, "background": "white"})).unwrap();
    session.execute("select.rect", json!({"x": 8, "y": 17, "width": 8, "height": 8})).unwrap();
    let current = session.active().unwrap();
    let plan = |fill_edits| {
        content_aware_plan(&current.doc, current.active_layer.unwrap(), &json!({"sampling": "rectangular", "fillEdits": fill_edits}), "edit.contentAwareFill")
    };
    let points = json!([[28.75, 20], [42.75, 20], [42.75, 38], [28.75, 38]]);
    let edit = |op, anti_alias, feather| json!({"op": op, "points": points, "antiAlias": anti_alias, "feather": feather});
    let hard = plan(json!([{"op": "add", "points": points}])).unwrap();
    let explicit_hard = plan(json!([edit("add", false, 0)])).unwrap();
    assert_eq!(hard.cover, explicit_hard.cover);
    assert_eq!(hard.hole, explicit_hard.hole);
    assert_eq!(at(&hard, 28, 28), (0.0, false, true));

    let smooth = plan(json!([edit("add", true, 0)])).unwrap();
    assert_eq!(at(&smooth, 10, 20), (1.0, true, false), "Add retains the original selection");
    assert_eq!(at(&smooth, 35, 28), (1.0, true, false), "the added interior fills at full coverage");
    let (edge, hole, source) = at(&smooth, 28, 28);
    assert!((0.0..1.0).contains(&edge) && edge > 0.0 && hole && !source, "the antialiased edge is filled fractionally and cannot sample itself");

    let soft = plan(json!([edit("add", true, 3)])).unwrap();
    let (edge, hole, source) = at(&soft, 27, 28);
    assert!(edge > 0.0 && edge < 1.0 && hole && !source, "feather reaches beyond the hard polygon");
    assert_eq!(at(&smooth, 27, 28), (0.0, false, true));

    let removed = plan(json!([edit("add", true, 3), edit("subtract", true, 3)])).unwrap();
    assert_eq!(at(&removed, 10, 20), (1.0, true, false));
    assert_eq!(at(&removed, 27, 28).0, 0.0, "subtracting the same lasso leaves no antialiased fringe");
    assert!(plan(json!([edit("add", true, 1001)])).is_err());
    assert!(plan(json!([{"op":"add", "points":points, "antiAlias":"true"}])).is_err());
}
