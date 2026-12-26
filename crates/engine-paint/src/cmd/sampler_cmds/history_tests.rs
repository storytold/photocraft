use super::*;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s
}

fn samplers(s: &mut Session) -> Value {
    s.execute("view.colorSamplers.list", json!({})).unwrap()["samplers"].clone()
}

fn check_step(s: &mut Session, cmd: &str, params: Value, label: &str) {
    let before = samplers(s);
    let steps = s.active().unwrap().history.past_len();
    s.execute(cmd, params).unwrap();
    let after = samplers(s);
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some(label));

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(s), before);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(samplers(s), after);
}

#[test]
fn sampler_commands_record_undoable_history() {
    let mut s = session();
    for (x, y) in [(3, 4), (8, 9), (12, 15)] {
        check_step(&mut s, "view.colorSamplers.add", json!({"x": x, "y": y}), "New Color Sampler");
    }
    check_step(&mut s, "view.colorSamplers.move", json!({"index": 1, "x": 6, "y": 7}), "Drag Color Sampler");
    check_step(&mut s, "view.colorSamplers.delete", json!({"index": 1}), "Delete Color Sampler");
    assert_eq!(samplers(&mut s)[1]["position"], json!([12.5, 15.5]));
    assert_eq!(samplers(&mut s)[1]["number"], 2);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&mut s).as_array().unwrap().len(), 3);
    check_step(&mut s, "view.colorSamplers.clear", json!({}), "Delete Color Sampler");
    assert_eq!(samplers(&mut s), json!([]));
    assert!(!s.active().unwrap().is_dirty());
}

#[test]
fn sampler_undo_crosses_a_gap_after_the_pinned_history_source() {
    let mut s = session();
    s.active_mut().unwrap().history.max_states = 3;
    s.execute("history.setSource", json!({"state": 0})).unwrap();
    s.execute("view.colorSamplers.add", json!({"x": 3, "y": 4})).unwrap();
    s.execute("view.colorSamplers.add", json!({"x": 8, "y": 9})).unwrap();
    let before_move = samplers(&mut s);
    s.execute("view.colorSamplers.move", json!({"index": 1, "x": 12, "y": 14})).unwrap();
    let after_move = samplers(&mut s);

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), before_move);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), json!([]));
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), before_move);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), after_move);
}

#[test]
fn refused_sampler_edits_leave_undo_and_redo_intact() {
    let mut s = session();
    for x in 0..10 {
        s.execute("view.colorSamplers.add", json!({"x": x, "y": 1})).unwrap();
    }
    s.execute("view.colorSamplers.delete", json!({"index": 0})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let before = samplers(&mut s);
    let st = s.active().unwrap();
    let history = st.history.entries();
    let redo: Vec<_> = st.history.redo_labels().map(str::to_owned).collect();
    let revision = st.revision;
    for (cmd, params) in [
        ("view.colorSamplers.add", json!({"x": 20, "y": 1})),
        ("view.colorSamplers.add", json!({"x": -1, "y": 1})),
        ("view.colorSamplers.move", json!({"index": 0, "x": 1, "y": f64::NAN})),
        ("view.colorSamplers.move", json!({"index": 100, "x": 1, "y": 1})),
        ("view.colorSamplers.move", json!({"x": 1, "y": 1})),
        ("view.colorSamplers.delete", json!({"index": 100})),
        ("view.colorSamplers.delete", json!({})),
    ] {
        assert!(s.execute(cmd, params).is_err(), "{cmd}");
    }
    let st = s.active().unwrap();
    assert_eq!(st.history.entries(), history);
    assert!(st.history.redo_labels().eq(redo.iter().map(String::as_str)));
    assert_eq!(st.revision, revision);
    assert_eq!(samplers(&mut s), before);
}

#[test]
fn sampler_edits_stay_in_history_after_clear_history_is_undone() {
    let mut s = session();
    s.execute("view.colorSamplers.add", json!({"x": 3, "y": 4})).unwrap();
    let before = samplers(&mut s);
    s.execute("history.clear", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), before);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), json!([]));
}

#[test]
fn samplers_match_the_canvas_across_undo_and_redo_of_a_geometry_step() {
    let grow = ("image.canvasSize", json!({"width": 50, "height": 40, "anchor": "bottomRight"}));
    let crop = ("image.crop", json!({"x": 5, "y": 5, "width": 20, "height": 20}));
    let perspective = ("image.perspectiveCrop", json!({"corners": [[5, 5], [35, 5], [35, 25], [5, 25]]}));
    for (cmd, params) in [grow, crop, perspective] {
        let mut s = session();
        s.execute("view.colorSamplers.add", json!({"x": 3, "y": 4})).unwrap();
        s.execute("view.colorSamplers.add", json!({"x": 12, "y": 14})).unwrap();
        let placed = samplers(&mut s);
        s.execute(cmd, params).unwrap();
        let moved = samplers(&mut s);
        assert_ne!(moved, placed, "{cmd}");
        let kept = if cmd == "image.canvasSize" { 2 } else { 1 };
        assert_eq!(moved.as_array().unwrap().len(), kept, "{cmd} drops the point outside");

        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(samplers(&mut s), placed, "{cmd}");
        s.execute("edit.undo", json!({})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(samplers(&mut s), json!([]), "{cmd}");
        for _ in 0..3 {
            s.execute("edit.redo", json!({})).unwrap();
        }
        assert_eq!(samplers(&mut s), moved, "{cmd}");
    }
}

#[test]
fn non_linear_sampler_steps_cross_retained_rows_in_order() {
    let mut s = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("view.colorSamplers.add", json!({"x": 3, "y": 4})).unwrap();
    let first = samplers(&mut s);
    s.execute("view.colorSamplers.add", json!({"x": 8, "y": 9})).unwrap();
    let second = samplers(&mut s);
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("view.colorSamplers.clear", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), second);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), first);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), second);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), json!([]));
}

#[test]
fn deleting_a_sampler_history_row_preserves_the_surrounding_states() {
    let mut s = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("view.colorSamplers.add", json!({"x": 3, "y": 4})).unwrap();
    let first = samplers(&mut s);
    s.execute("view.colorSamplers.add", json!({"x": 8, "y": 9})).unwrap();
    s.execute("view.colorSamplers.move", json!({"index": 1, "x": 12, "y": 14})).unwrap();
    let moved = samplers(&mut s);
    let current = s.active().unwrap().history.past_len();
    s.execute("history.deleteState", json!({"state": current - 1})).unwrap();
    // Edit › Undo right after the delete would bring the row back (#30343); a click on the row
    // before steps back over the merged step instead.
    let current = s.active().unwrap().history.past_len();
    s.execute("history.selectState", json!({"state": current - 1})).unwrap();
    assert_eq!(samplers(&mut s), first);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(samplers(&mut s), moved);
}

#[test]
fn clearing_an_empty_sampler_list_leaves_history_alone() {
    let mut s = session();
    let history = s.active().unwrap().history.entries();
    assert_eq!(s.execute("view.colorSamplers.clear", json!({})).unwrap(), json!({"deleted": 0, "remaining": 0}));
    assert_eq!(s.active().unwrap().history.entries(), history);
}

/// BUG-DUPLICATE-IMAGE-DROPS-COLOR-SAMPLERS (#33277).
#[test]
fn a_duplicated_document_gets_its_own_copy_of_the_samplers() {
    for merged in [false, true] {
        let mut s = session();
        for (x, y) in [(3, 4), (12, 15)] {
            s.execute("view.colorSamplers.add", json!({"x": x, "y": y})).unwrap();
        }
        let source = samplers(&mut s);
        s.execute("image.duplicate", json!({"mergedOnly": merged})).unwrap();
        assert_eq!(s.documents().len(), 2);
        assert_eq!(samplers(&mut s), source, "merged={merged}");

        s.execute("view.colorSamplers.move", json!({"index": 0, "x": 20, "y": 21})).unwrap();
        s.execute("view.colorSamplers.delete", json!({"index": 1})).unwrap();
        assert_eq!(samplers(&mut s).as_array().unwrap().len(), 1);
        s.set_active(0);
        assert_eq!(samplers(&mut s), source, "merged={merged}: the copy's edits reached the source");
    }
}
