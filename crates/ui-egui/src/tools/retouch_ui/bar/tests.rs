//! Retouch options-bar behaviour that needs the whole bar host: the Content-Aware Move box
//! disabling its cells, a stored fraction surviving the Blur, Sharpen and Smudge bars, and the healing radios
//! laid out in one row.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{answer, pending};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// The options bar of `app`, rendered through the real host on the app's own context.
fn bar(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h =
        Harness::builder().with_size(vec2(1600.0, 200.0)).with_context(app.ctx().clone()).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

fn new_app(width: u32, height: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": width, "height": height})).unwrap();
    app
}

/// Lassos a square and drops it with Transform On Drop on, which raises the CAM box.
fn raise_cam_box(app: &mut PhotocraftApp) {
    app.ui.tool = Tool::ContentAwareMove;
    app.ui.tool_options.cam_transform_on_drop = true;
    let m = egui::Modifiers::NONE;
    let drag = |app: &mut PhotocraftApp, path: &[[f64; 2]]| {
        let ([x, y], rest) = (path[0], &path[1..]);
        tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, m);
        for &[x, y] in rest {
            tool_event(app, ToolEvent::Move { x, y, pressure: 1.0 }, m);
        }
        let [x, y] = path[path.len() - 1];
        tool_event(app, ToolEvent::Up { x, y }, m);
    };
    drag(app, &[[6.0, 14.0], [38.0, 14.0], [38.0, 46.0], [6.0, 46.0]]);
    drag(app, &[[22.0, 30.0], [50.0, 30.0], [72.0, 30.0]]);
}

#[test]
fn a_live_transform_box_disables_the_content_aware_move_cells() {
    let mut app = new_app(100, 60);
    raise_cam_box(&mut app);
    assert!(crate::cam_transform::active(&app), "a_live_transform_box_disables_the_content_aware_move_cells: the drop raises the box: {}", app.ui.status);
    assert!(pending(&app, Tool::ContentAwareMove).is_some(), "a_live_transform_box_disables_the_content_aware_move_cells: the bar has a pending box");
    let steps = app.session.active().unwrap().history.past_len();

    let mut h = bar(app);
    for (role, label) in [
        (Role::ComboBox, "Mode"),
        (Role::SpinButton, "Structure"),
        (Role::SpinButton, "Color"),
        (Role::CheckBox, "Sample All Layers"),
        (Role::CheckBox, "Transform On Drop"),
    ] {
        let node = h
            .query_all_by_role(role)
            .find(|n| n.accesskit_node().label().as_deref() == Some(label))
            .unwrap_or_else(|| panic!("a_live_transform_box_disables_the_content_aware_move_cells: the {label} cell"));
        assert!(node.accesskit_node().is_disabled(), "a_live_transform_box_disables_the_content_aware_move_cells: {label} is disabled while the box is up");
    }
    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "a_live_transform_box_disables_the_content_aware_move_cells: no dialog opens");

    answer(h.state_mut(), Tool::ContentAwareMove, false, true);
    h.run_steps(4);
    assert!(!crate::cam_transform::active(h.state()), "a_live_transform_box_disables_the_content_aware_move_cells: cancel drops the box");
    assert_eq!(
        h.state().session.active().unwrap().history.past_len(),
        steps,
        "a_live_transform_box_disables_the_content_aware_move_cells: cancel adds no history step"
    );
}

#[test]
fn showing_a_bar_keeps_a_stored_fraction() {
    let mut app = new_app(80, 80);
    let o = &mut *app.ui.tool_options;
    (o.strength, o.sharpen_strength, o.smudge_strength) = (33.7, 33.7, 33.7);
    app.ui.tool = Tool::Blur;
    let mut h = bar(app);
    for tool in [Tool::Blur, Tool::Sharpen, Tool::Smudge, Tool::Blur] {
        h.state_mut().ui.tool = tool;
        h.run_steps(5);
        let o = &h.state().ui.tool_options;
        assert_eq!(
            [o.strength, o.sharpen_strength, o.smudge_strength],
            [33.7; 3],
            "showing_a_bar_keeps_a_stored_fraction: showing the {tool:?} bar leaves the fraction"
        );
    }
}

/// #33405: Strength typed for one of Blur, Sharpen and Smudge is that tool's alone, in the bar and in its strokes, and
/// so is Reset Tool.
#[test]
fn blur_sharpen_and_smudge_keep_their_own_strength() {
    const TOOLS: [Tool; 3] = [Tool::Blur, Tool::Sharpen, Tool::Smudge];
    let mut h = bar(new_app(80, 80));
    let show = |h: &mut Harness<'static, Box<PhotocraftApp>>, tool: Tool| {
        h.state_mut().ui.tool = tool;
        h.run_steps(4);
    };
    let strokes =
        |h: &Harness<'static, Box<PhotocraftApp>>| TOOLS.map(|tool| crate::retouch_ui::dab_params(h.state(), tool).unwrap().1["strength"].as_f64().unwrap());
    let type_text = |h: &mut Harness<'static, Box<PhotocraftApp>>, text: &str| {
        h.get_by_role_and_label(Role::SpinButton, "Strength").click();
        h.run_steps(1);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(1);
    };
    for (tool, typed) in TOOLS.into_iter().zip(["37", "62", "81"]) {
        show(&mut h, tool);
        type_text(&mut h, typed);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
    }
    assert_eq!(strokes(&h), [37.0, 62.0, 81.0]);
    for (tool, want) in TOOLS.into_iter().zip([37.0, 62.0, 81.0]) {
        show(&mut h, tool);
        let shown = h.get_by_role_and_label(Role::SpinButton, "Strength").accesskit_node().numeric_value();
        assert_eq!(shown, Some(want), "the {tool:?} bar shows its own value again");
    }

    // Text still in Blur's field when a command switches the tool is not Sharpen's.
    show(&mut h, Tool::Blur);
    type_text(&mut h, "12");
    show(&mut h, Tool::Sharpen);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(strokes(&h)[1..], [62.0, 81.0], "Blur's pending text stays out of the others");

    let ctx = h.ctx.clone();
    h.state_mut().ui.tool_options.protect_detail = false;
    show(&mut h, Tool::Blur);
    crate::menus::invoke(h.state_mut(), &ctx, crate::tool_reset::RESET, json!({})).unwrap();
    assert_eq!(strokes(&h), [50.0, 62.0, 81.0], "Reset Tool on Blur leaves the others");
    assert!(!h.state().ui.tool_options.protect_detail, "Protect Detail is Sharpen's");
}

/// #33405: ⌥ swaps Blur and Sharpen for one stroke, which keeps the Strength of the pressed tool, the one the bar shows.
#[test]
fn alt_swapped_blur_and_sharpen_strokes_use_the_pressed_tools_strength() {
    // How far an ⌥ drag along a grey edge moves the pixels, and the name of its History state.
    let alt_drag = |tool: Tool, blur: f32, sharpen: f32| {
        let mut app = new_app(80, 80);
        app.run("edit.fill", json!({"color": "#a0a0a0"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 80})).unwrap();
        app.run("edit.fill", json!({"color": "#606060"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.ui.tool = tool;
        app.sync_views();
        app.session.tools.brush.size = 20.0;
        (app.ui.tool_options.strength, app.ui.tool_options.sharpen_strength) = (blur, sharpen);
        let row = |app: &PhotocraftApp| {
            let st = app.session.active().unwrap();
            let s = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            (30..50).map(|x| s.rgba(x, 40)[0]).collect::<Vec<f32>>()
        };
        let before = row(&app);
        let alt = egui::Modifiers::ALT;
        tool_event(&mut app, ToolEvent::Down { x: 40.0, y: 30.0, pressure: 1.0 }, alt);
        for y in [40.0, 50.0] {
            tool_event(&mut app, ToolEvent::Move { x: 40.0, y, pressure: 1.0 }, alt);
        }
        tool_event(&mut app, ToolEvent::Up { x: 40.0, y: 50.0 }, alt);
        assert!(app.retouch_from_live, "{tool:?}: the ⌥ release took the live preview's pixels, so the preview used the same Strength");
        let moved: f32 = before.iter().zip(row(&app)).map(|(a, b)| (a - b).abs()).sum();
        (moved, app.session.active().unwrap().history.undo_label().map(str::to_owned))
    };
    for (tool, swapped) in [(Tool::Blur, "Sharpen Tool"), (Tool::Sharpen, "Blur Tool")] {
        let own = |own: f32, other: f32| if tool == Tool::Blur { alt_drag(tool, own, other) } else { alt_drag(tool, other, own) };
        let (strong, weak) = (own(100.0, 5.0), own(5.0, 100.0));
        assert_eq!(strong.1.as_deref(), Some(swapped));
        assert!(strong.0 > weak.0 * 2.0, "{tool:?} at 100 % moves more than at 5 %: {strong:?} {weak:?}");
    }
}

/// Checks that the radios in `labels` sit side by side on the row of the `row` cell (role, label), after the
/// group's `caption` label when given.
fn assert_radios_in_row(h: &Harness<'_, Box<PhotocraftApp>>, test: &str, row: (Role, &str), labels: &[&str], caption: Option<&str>) {
    let bounds = h.get_by_role_and_label(Role::Group, "Options").rect();
    let row = h.get_by_role_and_label(row.0, row.1).rect();
    let mut left = caption.map_or(f32::MIN, |c| h.get_by_role_and_label(Role::Label, c).rect().right());
    for label in labels {
        let r = h.get_by_role_and_label(Role::RadioButton, label).rect();
        assert!(r.width() > 0.0 && r.height() > 0.0, "{test}: {label} has a rect: {r:?}");
        assert!(bounds.contains_rect(r), "{test}: {label} fits inside the bar {bounds:?}: {r:?}");
        assert!((row.top()..=row.bottom()).contains(&r.center().y), "{test}: {label} sits on the bar's row {row:?}: {r:?}");
        assert!(r.left() >= left, "{test}: {label} sits right of the cell before it ({left}): {r:?}");
        left = r.right();
    }
}

#[test]
fn spot_healing_and_patch_show_every_radio_side_by_side() {
    let test = "spot_healing_and_patch_show_every_radio_side_by_side";
    let mut app = new_app(100, 60);
    app.ui.tool = Tool::SpotHealing;
    let h = bar(app);
    let row = (Role::CheckBox, "Sample All Layers");
    assert_radios_in_row(&h, test, row, &["Content-Aware", "Create Texture", "Proximity Match"], Some("Type"));

    let mut app = new_app(100, 60);
    app.ui.tool = Tool::Patch;
    let h = bar(app);
    assert_radios_in_row(&h, test, (Role::ComboBox, "Patch"), &["Source", "Destination"], None);
}

#[test]
fn spot_healing_mode_can_be_changed_by_keyboard_without_an_undo_step_and_reset() {
    let mut app = new_app(100, 60);
    app.ui.tool = Tool::SpotHealing;
    let mut h = bar(app);
    let steps = h.state().session.active().unwrap().history.past_len();
    let combo = |h: &Harness<'_, Box<PhotocraftApp>>| {
        let node = h.get_by_role_and_label(Role::ComboBox, "Mode");
        (node.accesskit_node().value().unwrap_or_default().to_string(), node.is_focused())
    };
    assert_eq!(combo(&h).0, "Normal");

    h.get_by_role_and_label(Role::ComboBox, "Mode").focus();
    h.run_steps(2);
    assert!(combo(&h).1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_role(Role::ListBox).is_some());
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(combo(&h), ("Replace".into(), true));
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);

    tool_event(h.state_mut(), ToolEvent::Down { x: 40.0, y: 30.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(h.state_mut(), ToolEvent::Up { x: 40.0, y: 30.0 }, egui::Modifiers::NONE);
    let (command, params) = h.state().session.journal.last().unwrap();
    assert_eq!(command, "paint.spotHealing");
    assert_eq!(params["mode"], json!("replace"));

    let ctx = h.state().ctx().clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(combo(&h).0, "Normal");
}
