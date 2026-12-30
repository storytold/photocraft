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

    // An outline twice round fills its middle, hard or antialiased (#33243).
    let twice = [[30, 20], [50, 20], [50, 40], [30, 40], [30, 20], [35, 25], [45, 25], [45, 35], [35, 35], [35, 25]];
    for anti_alias in [false, true] {
        let filled = plan(json!([{"op": "add", "points": twice, "antiAlias": anti_alias}])).unwrap();
        assert_eq!(at(&filled, 40, 30), (1.0, true, false), "anti-alias {anti_alias}");
    }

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

#[test]
fn off_canvas_lassos_do_not_expand_the_working_window() {
    use super::lasso_reach;
    use photocraft_geom::Rect;

    // A large virtual canvas exercises the planner's reach calculation without allocating its pixels.
    let canvas = Rect::new(0, 0, 100_000, 100_000);
    let selection = Rect::new(10, 10, 20, 20);
    let outside = [[-900_000.0, 10.0], [-800_000.0, 10.0], [-800_000.0, 20.0]];
    assert_eq!(lasso_reach(selection, &outside, 1000.0, canvas), selection);
    let crossing = [[-900_000.0, 10.0], [5.0, 10.0], [5.0, 20.0]];
    let reach = lasso_reach(selection, &crossing, 2.0, canvas);
    assert!(reach.x0 >= -20 && reach.x1 < 100, "only the clipped bounds contribute");
}

#[test]
fn off_canvas_edits_obey_each_operation() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    session.execute("select.rect", json!({"x": 8, "y": 12, "width": 8, "height": 8})).unwrap();
    let current = session.active().unwrap();
    let plan = |edits| {
        content_aware_plan(&current.doc, current.active_layer.unwrap(), &json!({"sampling": "rectangular", "fillEdits": edits}), "edit.contentAwareFill")
    };
    let outside = json!([[-4, 12], [-1, 12], [-1, 20], [-4, 20]]);
    let edit = |op| json!({"op": op, "points": outside, "feather": 8});
    let original = plan(json!([])).unwrap();
    for op in ["add", "subtract"] {
        let result = plan(json!([edit(op)])).unwrap();
        assert_eq!(at(&result, 10, 15), at(&original, 10, 15));
        assert_eq!(result.hole.iter().filter(|&&h| h).count(), original.hole.iter().filter(|&&h| h).count());
    }
    for op in ["new", "intersect"] {
        let error = plan(json!([edit(op)])).err().expect("the selection is cleared");
        assert!(error.to_string().contains("the fill area is empty"), "{op}: {error}");
    }
}

#[test]
fn untouched_float_selection_keeps_precision_beside_soft_and_hard_hits() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    session
        .edit("float selection", |doc, _| {
            let mut selection = photocraft_raster::Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
            selection.fill_rect(photocraft_geom::Rect::new(8, 12, 16, 20), &[0.314159]);
            doc.selection = Some(selection);
            Ok(())
        })
        .unwrap();
    let current = session.active().unwrap();
    let plan = |edits| {
        content_aware_plan(&current.doc, current.active_layer.unwrap(), &json!({"sampling": "rectangular", "fillEdits": edits}), "edit.contentAwareFill")
            .unwrap()
    };
    let points = json!([[30.25, 12], [40.25, 12], [40.25, 22], [30.25, 22]]);
    let original = plan(json!([]));
    let precise = at(&original, 10, 15).0;
    assert!((precise - 0.314159).abs() < 1e-6);
    for op in ["add", "subtract"] {
        for anti_alias in [false, true] {
            let result = plan(json!([{"op": op, "points": points, "antiAlias": anti_alias}]));
            assert_eq!(at(&result, 10, 15).0, precise, "{op} leaves untouched float coverage intact");
        }
    }
    let paired = plan(json!([
        {"op": "add", "points": points, "antiAlias": true, "feather": 3},
        {"op": "subtract", "points": points, "antiAlias": true, "feather": 3}
    ]));
    assert_eq!(paired.rect, original.rect, "paired hits leave the original bounds");
    assert_eq!(paired.cover, original.cover, "paired hits cancel on the byte grid");
    assert_eq!(at(&paired, 10, 15).0, precise);
}

#[test]
fn sub_byte_hits_preserve_original_coverage_for_add_and_subtract() {
    use super::{SelOp, lasso_coverage};

    let previous = 0.314159_f32;
    let incoming = 0.001_f32;
    assert!(incoming > 0.0 && (incoming * 255.0).round() == 0.0);
    for op in [SelOp::Add, SelOp::Subtract] {
        assert_eq!(lasso_coverage(previous, incoming, op), previous);
    }
    for op in [SelOp::New, SelOp::Intersect] {
        assert_eq!(lasso_coverage(previous, incoming, op), 0.0);
    }
    let hit = 0.25;
    let added = lasso_coverage(0.0, hit, SelOp::Add);
    assert_eq!(lasso_coverage(added, hit, SelOp::Subtract), 0.0);
}
