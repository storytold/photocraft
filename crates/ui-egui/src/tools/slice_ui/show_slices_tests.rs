//! #26607: View › Show › Slices hides the marks of both slice tools, and drawing a slice shows them again.
use super::super::slice_auto_slice_overlay_tests::marks;
use super::super::*;

#[test]
fn hidden_slice_marks_return_after_drawing_a_slice() {
    use crate::canvas::{ToolEvent, tool_event};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("slice.new", json!({"rect": [40, 40, 80, 50]})).unwrap();
    app.session.prefs.edit(|prefs| prefs.guides_grid_and_slices.slice_color = "#ff00ff".into());
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [200.0, 150.0];
    app.ui.views[0].clear_pending();
    app.ui.panels.context_task_bar = false;
    app.ui.view.extras = true;
    app.ui.view.show.slices = false;
    for tool in [Tool::Move, Tool::Slice, Tool::SliceSelect] {
        app.ui.tool = tool;
        let hidden = marks(&mut app);
        assert!(hidden.numbers.is_empty() && hidden.dashes == 0 && hidden.dots == 0 && hidden.solid == 0, "{tool:?}");
    }

    let m = egui::Modifiers::NONE;
    let first = app.session.active().unwrap().doc.slices.list[0].id;
    crate::canvas::testing::click(&mut app, [80.0, 65.0], m);
    assert_eq!(app.ui.slices.selected, Some(number_of(&app, first).unwrap()), "Slice Select still picks the hidden slice");
    assert_eq!(crate::view_cmds::checked(&app, "view.show.slices"), Some(false));

    app.ui.tool = Tool::Slice;
    tool_event(&mut app, ToolEvent::Down { x: 180.0, y: 130.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Move { x: 220.0, y: 160.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Up { x: 260.0, y: 190.0 }, m);
    assert_eq!(app.session.active().unwrap().doc.slices.list.len(), 2);
    assert_eq!(crate::view_cmds::checked(&app, "view.show.slices"), Some(true));
    let shown = marks(&mut app);
    assert!(shown.dots > 0);
    for slice in &app.session.active().unwrap().doc.slices.list {
        let number = number_of(&app, slice.id).unwrap();
        assert!(shown.numbers.contains(&format!("{number:02}")), "the badge for slice {number} returns");
    }
}
