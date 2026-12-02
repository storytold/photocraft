use super::*;
use egui::{Pos2, RawInput, Rect, vec2};
use photocraft_engine::Session;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":100,"height":80})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Brush;
    app
}

fn open(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "ui.symmetryTransform", json!({})).unwrap();
}

fn is_valid(app: &PhotocraftApp) -> bool {
    app.ui.symmetry_transform.as_ref().is_some_and(|t| valid(app, t))
}

fn canvas_pass(app: &mut PhotocraftApp, focused: bool) {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(500.0, 400.0));
    ctx.run_ui(RawInput { focused, screen_rect: Some(rect), ..Default::default() }, |ui| canvas_controls(ui, app, rect)).textures_delta.clear();
}

#[test]
fn cancel_competing_edits_tool_document_and_focus_changes_drop_only_the_preview() {
    let mut app = app();
    app.run("paint.setSymmetry", json!({"mode":"vertical"})).unwrap();
    open(&mut app);
    assert!(app.ui.symmetry_transform.as_ref().and_then(|t| session_tool(&app, t)).is_some());
    app.run("document.inspect", json!({})).unwrap();
    assert!(is_valid(&app));
    finish_tool(&mut app, vec![SymmetryEvent::Discard]);
    assert!(app.ui.symmetry_transform.is_none());
    assert_eq!(preset(&app).unwrap().center, [50.0, 40.0]);

    open(&mut app);
    app.run("paint.setSymmetry", json!({"mode":"horizontal"})).unwrap();
    assert!(app.ui.symmetry_transform.is_none());

    for change in 0..3 {
        open(&mut app);
        match change {
            0 => app.ui.tool = Tool::Pencil,
            1 => {
                app.session.execute("layer.new.layer", json!({})).unwrap();
            }
            _ => {
                app.session.execute("file.new", json!({"width":10,"height":10})).unwrap();
            }
        }
        assert!(!is_valid(&app), "change {change} invalidates the session");
        app.ui.tool = Tool::Brush;
        if change == 2 {
            assert!(app.session.set_active(0));
        }
        app.ui.symmetry_transform = None;
    }

    open(&mut app);
    canvas_pass(&mut app, true);
    assert!(app.ui.symmetry_transform.is_some());
    canvas_pass(&mut app, false);
    assert!(app.ui.symmetry_transform.is_none());
    assert_eq!(preset(&app).unwrap().mode, SymmetryMode::Horizontal);
}

#[test]
fn menu_selects_all_modes_resets_positions_and_preserves_work_path_choice() {
    let mut app = app();
    app.run("path.set", json!({"name":"work","path":{"subpaths":[{"knots":[[20,0],[20,80]]}]}})).unwrap();
    let ctx = app.ctx().clone();
    for mode in [FwMode::Vertical, FwMode::Horizontal, FwMode::Dual, FwMode::Diagonal] {
        pick(&mut app, &ctx, SymmetryCommand::Mode(mode));
        let p = preset(&app).unwrap();
        assert_eq!(Some(p.mode), mode_from_framework(mode));
        assert_eq!(p.center, [50.0, 40.0]);
    }
    pick(&mut app, &ctx, SymmetryCommand::FromPath("work".into()));
    assert_eq!(app.session.active().unwrap().symmetry.as_ref().unwrap().path_source(), Some("work"));
    assert!(!can_transform(&app));
    pick(&mut app, &ctx, SymmetryCommand::Off);
    assert!(preset(&app).is_none());
}

/// #19088: on a non-square canvas the drawn Diagonal guide is the line the brush mirrors across,
/// also after Transform Symmetry turns it.
#[test]
fn diagonal_guide_is_the_line_the_brush_mirrors_across() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":800,"height":600})).unwrap();
    app.ui.tool = Tool::Brush;
    let page = Size::new(800.0, 600.0);
    let mirrors_across_the_guide = |p: PresetSymmetry| {
        let [guide] = to_framework(p).unwrap().segments(page)[..] else { panic!("one diagonal guide") };
        let dot = photocraft_paint::StrokePoint { x: 170.0, y: 142.0, ..Default::default() };
        let mirrored = &p.reflected_passes(&[dot])[0][0];
        // Reflecting across the drawn line gives the brush's copy: the midpoint lies on it and
        // the jump is square to it.
        let along = guide.p1 - guide.p0;
        let mid = Point::new((dot.x + mirrored.x) / 2.0, (dot.y + mirrored.y) / 2.0) - guide.p0;
        let jump = (mirrored.x - dot.x, mirrored.y - dot.y);
        assert!(along.cross(mid).abs() / along.hypot() < 1e-6, "the mirror's midpoint is off the guide {guide:?}");
        assert!((along.x * jump.0 + along.y * jump.1).abs() / along.hypot() < 1e-6, "the mirror is not square to the guide {guide:?}");
        assert!(jump.0.hypot(jump.1) > 1.0, "the test dot is off the axis");
    };
    app.run("paint.setSymmetry", json!({"mode":"diagonal"})).unwrap();
    let p = preset(&app).unwrap();
    let d = p.directions()[0];
    assert!((d[1] / d[0] - 0.75).abs() < 1e-9, "the painting axis follows the 800x600 diagonal: {d:?}");
    mirrors_across_the_guide(p);
    app.run("paint.setSymmetry", json!({"mode":"diagonal","center":[300.0,200.0],"rotation":p.rotation + 30.0})).unwrap();
    mirrors_across_the_guide(preset(&app).unwrap());
}
