//! #14287: the existing PhotoCraft naming form opens ready for keyboard input.
//! Path resolution, thumbnail rendering and name validation have independent coverage.
use craft::keymap::Mods;
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::vector::{Knot, Path, PathOp, Subpath};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const COMMAND: &str = "edit.defineCustomShape";
type H = Harness<'static, Box<PhotocraftApp>>;
type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

fn outline() -> Path {
    Path {
        subpaths: vec![Subpath {
            knots: [[20.0, 20.0], [100.0, 20.0], [100.0, 60.0], [20.0, 60.0]].into_iter().map(|[x, y]| Knot::corner(x, y)).collect(),
            closed: true,
            op: PathOp::Combine,
        }],
        ..Default::default()
    }
}

fn harness(defined: usize) -> Fallible<H> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"name":"Unrelated document name","width":400,"height":300}))?;
    session.edit("Synthetic path", |doc, _| {
        doc.work_path = Some(outline());
        Ok(())
    })?;
    for index in 0..defined {
        session.execute(COMMAND, json!({"path":"work","name":format!("Earlier definition {index}")}))?;
    }
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 850.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Services::default());
        app.background_jobs = false;
        app.ui.tool = crate::state::Tool::Pen;
        app.ui.selected_path = Some("work".into());
        app
    });
    h.run_steps(3);
    Ok(h)
}

fn open(h: &mut H, pen: bool) -> Fallible<DialogId> {
    let ctx = h.ctx.clone();
    if pen {
        if !crate::canvas::canvas_tool_menu::open_at(h.state_mut(), crate::state::Tool::Pen, Mods::NONE, egui::pos2(30.0, 30.0), [20.0, 20.0], None) {
            return Err("the Pen canvas menu did not open".into());
        }
        crate::canvas::canvas_tool_menu::choose(h.state_mut(), &ctx, COMMAND);
    } else {
        crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({}))?;
    }
    let id = h.state().framework.dialogs.stack().top().ok_or("the naming dialog did not open")?;
    h.run_steps(4);
    Ok(id)
}

#[test]
fn both_entry_points_open_shape_name_with_one_focused_fixed_name_field() {
    for pen in [false, true] {
        for defined in [0, 17] {
            let mut h = harness(defined).unwrap();
            open(&mut h, pen).unwrap();
            let dialog = h.get_by_role_and_label(Role::Dialog, "Shape Name");
            let inputs: Vec<_> = dialog.query_all_by_role(Role::TextInput).collect();
            let metadata: Vec<_> = inputs
                .iter()
                .map(|node| {
                    let ax = node.accesskit_node();
                    format!(
                        "id={:?} parent={:?} label={:?} hidden={} focused={} value={:?} bounds={:?}",
                        ax.id(),
                        ax.parent().map(|parent| parent.id()),
                        ax.label(),
                        ax.is_hidden(),
                        node.is_focused(),
                        node.value(),
                        ax.bounding_box()
                    )
                })
                .collect();
            // Craft folds egui's inner editor into the named field owner and hides that
            // implementation node. Count visible controls, retaining diagnostics for both.
            assert_eq!(
                inputs.iter().filter(|node| !node.accesskit_node().is_hidden()).count(),
                1,
                "only Name is visibly editable; pen={pen}, defined={defined}, inputs={metadata:?}"
            );
            assert_eq!(dialog.query_all_by_role(Role::ComboBox).filter(|node| !node.accesskit_node().is_hidden()).count(), 0, "no visible path selector");
            assert!(dialog.query_all_by_role_and_label(Role::TextInput, "Path").all(|node| node.accesskit_node().is_hidden()), "no visible Path field");
            let field = dialog.get_by_role_and_label(Role::TextInput, "Name");
            assert!(!field.accesskit_node().is_hidden(), "the named field is the visible owner; inputs={metadata:?}");
            assert!(field.is_focused(), "pen={pen}, defined={defined}");
            assert_eq!(field.value().as_deref(), Some("Shape 1"));
            assert_eq!(h.state().session.edit_state.custom_shapes.len(), defined);
        }
    }
}

#[test]
fn typing_without_select_all_replaces_the_suggestion_and_enter_confirms() {
    for pen in [false, true] {
        let mut h = harness(0).unwrap();
        open(&mut h, pen).unwrap();
        assert!(h.get_by_role_and_label(Role::TextInput, "Name").is_focused());
        h.event(egui::Event::Text("Typed shape".into()));
        h.run_steps(2);
        assert_eq!(h.get_by_role_and_label(Role::TextInput, "Name").value().as_deref(), Some("Typed shape"));
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Dialog, "Shape Name").is_none());
        let shapes = &h.state().session.edit_state.custom_shapes;
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].name, "Typed shape");
        assert_eq!(shapes[0].path, outline(), "the existing Work Path route is unchanged");
    }
}

#[test]
fn enter_keeps_shape_one_after_many_definitions() {
    for pen in [false, true] {
        let mut h = harness(17).unwrap();
        open(&mut h, pen).unwrap();
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Dialog, "Shape Name").is_none());
        assert_eq!(h.state().session.edit_state.custom_shapes.len(), 18);
        assert_eq!(h.state().session.edit_state.custom_shapes.last().unwrap().name, "Shape 1");
    }
}

#[test]
fn escape_stores_nothing_and_reopening_discards_the_cancelled_name() {
    for pen in [false, true] {
        let mut h = harness(0).unwrap();
        let before = h.state().session.active().unwrap().doc.clone();
        let history = h.state().session.active().unwrap().history.past_len();
        open(&mut h, pen).unwrap();
        h.event(egui::Event::Text("Cancelled shape".into()));
        h.run_steps(2);
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Dialog, "Shape Name").is_none());
        assert!(h.state().session.edit_state.custom_shapes.is_empty());
        assert_eq!(h.state().session.active().unwrap().doc.as_ref(), before.as_ref());
        assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
        open(&mut h, pen).unwrap();
        let field = h.get_by_role_and_label(Role::TextInput, "Name");
        assert!(field.is_focused());
        assert_eq!(field.value().as_deref(), Some("Shape 1"));
    }
}

#[test]
fn confirmed_custom_name_is_not_remembered_and_reopen_selects_the_whole_suggestion() {
    for pen in [false, true] {
        let mut h = harness(0).unwrap();
        open(&mut h, pen).unwrap();
        h.event(egui::Event::Text("First typed".into()));
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert_eq!(h.state().session.edit_state.custom_shapes.last().unwrap().name, "First typed");
        open(&mut h, pen).unwrap();
        let field = h.get_by_role_and_label(Role::TextInput, "Name");
        assert!(field.is_focused());
        assert_eq!(field.value().as_deref(), Some("Shape 1"));
        h.event(egui::Event::Text("Second typed".into()));
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert_eq!(h.state().session.edit_state.custom_shapes.len(), 2);
        assert_eq!(h.state().session.edit_state.custom_shapes.last().unwrap().name, "Second typed");
    }
}

#[test]
fn direct_command_name_defaults_and_invalid_path_refusal_are_unchanged() {
    let mut h = harness(0).unwrap();
    let explicit = h.state_mut().run(COMMAND, json!({"path":"work","name":"Script chosen"})).unwrap();
    assert_eq!(explicit["name"], "Script chosen");
    let implicit = h.state_mut().run(COMMAND, json!({"path":"work"})).unwrap();
    assert_eq!(implicit["name"], "Shape 2", "the engine's script fallback still counts definitions");
    let before = h.state().session.edit_state.custom_shapes.clone();
    assert!(h.state_mut().run(COMMAND, json!({"path":"missing","name":"Not stored"})).is_err());
    assert_eq!(h.state().session.edit_state.custom_shapes, before);
}

#[test]
fn submitting_the_same_default_twice_keeps_both_shapes_addressable() {
    for pen in [false, true] {
        let mut h = harness(0).unwrap();
        let rectangle = outline();
        let mut triangle = outline();
        triangle.subpaths[0].knots.pop();
        for path in [&rectangle, &triangle] {
            h.state_mut()
                .session
                .edit("Synthetic outline", |doc, _| {
                    doc.work_path = Some(path.clone());
                    Ok(())
                })
                .unwrap();
            h.state_mut().ui.selected_path = Some("work".into());
            open(&mut h, pen).unwrap();
            let field = h.get_by_role_and_label(Role::TextInput, "Name");
            assert!(field.is_focused());
            assert_eq!(field.value().as_deref(), Some("Shape 1"));
            h.key_press(egui::Key::Enter);
            h.run_steps(4);
            assert!(h.query_by_role_and_label(Role::Dialog, "Shape Name").is_none());
        }
        let shapes = &h.state().session.edit_state.custom_shapes;
        assert_eq!(shapes.len(), 2);
        assert_eq!((&*shapes[0].name, &shapes[0].path), ("Shape 1", &rectangle));
        assert_eq!((&*shapes[1].name, &shapes[1].path), ("Shape 1", &triangle));
        for (position, knots) in [(1, 3), (0, 4)] {
            let placed = h.state_mut().run("shape.presets.place", json!({"preset": "Shape 1", "group": "Custom Shapes", "position": position})).unwrap();
            let id = photocraft_doc::LayerId(placed["layer"].as_u64().unwrap());
            let layer = h.state().session.active().unwrap().doc.layer(id).unwrap();
            let photocraft_doc::LayerContent::Shape(shape) = &layer.content else { panic!("the preset places a shape layer") };
            assert_eq!(shape.path.subpaths[0].knots.len(), knots, "the position, not the repeated name, selects the geometry");
        }
    }
}
