//! #27835: another grid size for a Warp grid whose points were moved asks first. OK starts from the flat grid, Cancel
//! keeps the edit. A flat grid, an edited Default grid and a preset style change unasked and keep their shape. Driven
//! through the window: the Grid menu and the question's buttons are clicked.

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::CUSTOM_GRID;
use crate::PhotocraftApp;
use crate::dialogs::{alerts, warp_grid_prompt};
use crate::transform_tool::{BezierMesh, Warp, WarpStyle};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The window over a document with a 200 × 150 layer at (150,120), a smart object when `smart`, Free Transform open.
fn boxed(smart: bool) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 500, "height": 400})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 150, "y": 120, "width": 200, "height": 150})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        if smart {
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        app
    });
    h.run_steps(4);
    invoke(&mut h, "edit.freeTransform");
    h
}

fn warping() -> H {
    let mut h = boxed(false);
    invoke(&mut h, "edit.transform.warp");
    h
}

fn invoke(h: &mut H, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
}

fn warp(h: &H) -> Warp {
    h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("still warping").warp.clone()
}

fn mesh(h: &H) -> BezierMesh {
    warp(h).to_mesh(1, 1)
}

fn cells(h: &H) -> (usize, usize) {
    let mesh = mesh(h);
    (mesh.us.len() - 1, mesh.vs.len() - 1)
}

/// Moves the grid point `index` as a drag on the canvas does.
fn move_point(h: &mut H, index: usize) {
    let (mut mesh, bounds) = (mesh(h), warp(h).bounds);
    mesh.points[index][0] += 20.0;
    mesh.points[index][1] += 15.0;
    crate::transform_tool::warp::set_warp(h.state_mut(), Warp::custom(mesh, bounds));
    h.run_steps(2);
}

fn pick(h: &mut H, row: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Grid").click();
    h.run_steps(3);
    h.query_all_by_label(row).rfind(|n| n.accesskit_node().role() != Role::ComboBox).unwrap_or_else(|| panic!("a {row} row")).click();
    h.run_steps(4);
}

fn asks(h: &H) -> bool {
    alerts::prompt_tagged::<warp_grid_prompt::WarpGridAsk>(h.state()).is_some()
}

fn press(h: &mut H, button: &str) {
    assert!(asks(h), "the question is open");
    h.get_by_role_and_label(Role::Button, button).click();
    h.run_steps(4);
    assert!(!asks(h), "{button} closes the question");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// How far the surfaces of `a` and `b` lie apart at most.
fn apart(a: &BezierMesh, b: &BezierMesh) -> f64 {
    let at = |i: usize| i as f64 / 12.0;
    (0..=12)
        .flat_map(|i| (0..=12).map(move |j| (at(i), at(j))))
        .map(|(s, t)| {
            let (p, q) = (a.eval(s, t), b.eval(s, t));
            (p[0] - q[0]).hypot(p[1] - q[1])
        })
        .fold(0.0, f64::max)
}

#[test]
fn an_edited_grid_asks_and_ok_starts_flat_in_one_step() {
    for (row, now) in [("4 x 4", (4, 4)), ("Default", (1, 1))] {
        let mut h = warping();
        let flat = mesh(&h);
        pick(&mut h, "3 x 3");
        assert!(!asks(&h), "a flat grid changes at once");
        move_point(&mut h, 33);
        let edited = mesh(&h);
        pick(&mut h, row);
        assert_eq!(mesh(&h), edited, "{row}: nothing changes before the answer");
        press(&mut h, "Cancel");
        assert_eq!(mesh(&h), edited, "{row}: Cancel keeps the edit and the grid");
        pick(&mut h, row);
        press(&mut h, "OK");
        assert_eq!(cells(&h), now, "{row}");
        assert!(apart(&mesh(&h), &flat) < 1e-6, "{row}: the new grid is flat");
        assert!(h.state_mut().ui.transform.as_mut().unwrap().session.undo());
        assert_eq!(mesh(&h), edited, "{row}: one step of the session");
    }
}

#[test]
fn an_edited_default_grid_and_a_preset_keep_their_shape_unasked() {
    let mut h = warping();
    move_point(&mut h, 0);
    let edited = mesh(&h);
    pick(&mut h, "3 x 3");
    assert!(!asks(&h));
    assert_eq!(cells(&h), (3, 3));
    assert!(apart(&mesh(&h), &edited) < 1e-6, "the moved corner stays");

    let mut h = warping();
    let flat = mesh(&h);
    let bounds = warp(&h).bounds;
    crate::transform_tool::warp::set_warp(h.state_mut(), Warp { style: WarpStyle::Arc, bend: 50.0, ..Warp::none(bounds) });
    h.run_steps(2);
    pick(&mut h, "4 x 4");
    assert!(!asks(&h));
    assert_eq!((warp(&h).style, cells(&h)), (WarpStyle::Custom, (4, 4)));
    assert!(apart(&mesh(&h), &flat) > 10.0, "the arc stays");
}

#[test]
fn custom_grid_size_asks_too() {
    let mut h = warping();
    let flat = mesh(&h);
    pick(&mut h, "4 x 4");
    move_point(&mut h, 42);
    let edited = mesh(&h);
    pick(&mut h, "Custom…");
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(CUSTOM_GRID)).expect("the dialog").id;
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(4);
    assert_eq!(mesh(&h), edited);
    press(&mut h, "OK");
    assert_eq!(cells(&h), (3, 3));
    assert!(apart(&mesh(&h), &flat) < 1e-6);
}

#[test]
fn a_ticked_box_goes_ahead_unasked_from_then_on() {
    let mut h = warping();
    let flat = mesh(&h);
    pick(&mut h, "3 x 3");
    move_point(&mut h, 33);
    pick(&mut h, "4 x 4");
    let ctx = h.ctx.clone();
    let prompt = h.state_mut().framework.dialogs.get_mut::<StandardPrompt>().expect("the question");
    assert_eq!(prompt.json_fields().unwrap()["skip"], json!(false), "the box starts unticked");
    prompt.set_json_field(&ctx, "skip", json!(true)).unwrap();
    press(&mut h, "OK");
    move_point(&mut h, 42);
    pick(&mut h, "5 x 5");
    assert!(!asks(&h));
    assert_eq!(cells(&h), (5, 5));
    assert!(apart(&mesh(&h), &flat) < 1e-6);
}

/// A box scaled before Warp: its flat grid is the scaled box, neither an edit nor lost with the edits.
#[test]
fn a_flat_grid_stays_where_the_box_put_it() {
    for smart in [false, true] {
        let mut h = boxed(smart);
        h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(0.5, 0.8));
        h.run_steps(2);
        invoke(&mut h, "edit.transform.warp");
        let flat = mesh(&h);
        assert!(!warp(&h).is_identity(), "smart {smart}: the box carried the grid");
        pick(&mut h, "3 x 3");
        pick(&mut h, "4 x 4");
        assert!(!asks(&h), "smart {smart}: the scaled grid has no edits");
        assert_eq!(cells(&h), (4, 4));
        move_point(&mut h, 42);
        pick(&mut h, "3 x 3");
        press(&mut h, "OK");
        assert!(apart(&mesh(&h), &flat) < 1e-6, "smart {smart}: back to the scaled box");
    }
}

/// A smart object that stores a flat grid under a rotated placement: the grid opens flat over the turned picture's
/// upright box, as Warp lays it there (tilted, it would turn the picture again, #27072). It has no edits, and OK goes
/// back to it.
#[test]
fn a_stored_flat_grid_under_a_rotation_has_no_edits() {
    let mut h = boxed(true);
    crate::transform_tool::cancel(h.state_mut());
    h.state_mut().run("edit.transform", json!({"rotate": 30})).unwrap();
    h.state_mut().run("edit.transform.warpGrid", json!({"size": 3})).unwrap();
    h.run_steps(4);
    invoke(&mut h, "edit.transform.warp");
    let flat = mesh(&h);
    assert_eq!(cells(&h), (3, 3), "the stored grid opens");
    assert!(warp(&h).is_identity(), "it moves nothing");
    pick(&mut h, "4 x 4");
    assert!(!asks(&h), "nothing was moved");
    assert_eq!(cells(&h), (4, 4));
    assert!(apart(&mesh(&h), &flat) < 1e-6, "it stays flat");
    move_point(&mut h, 42);
    pick(&mut h, "3 x 3");
    press(&mut h, "OK");
    assert!(apart(&mesh(&h), &flat) < 1e-6, "back to the flat grid");
}

/// A flat grid that a perspective box carried while the warp was held is still flat.
#[test]
fn a_flat_grid_held_through_a_perspective_box_has_no_edits() {
    let pull = |h: &mut H| {
        h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
            b.quad[0].x += 40.0;
            b.quad[1].x -= 40.0;
        });
        h.run_steps(2);
    };
    let mut h = boxed(false);
    pull(&mut h);
    invoke(&mut h, "edit.transform.warp");
    pick(&mut h, "3 x 3");
    invoke(&mut h, "edit.transform.perspective");
    assert!(h.state().ui.transform.as_ref().unwrap().session.warp().is_none(), "the box is back");
    pull(&mut h);
    invoke(&mut h, "edit.transform.warp");
    assert_eq!(cells(&h), (3, 3), "Warp goes on with the held grid");
    pick(&mut h, "4 x 4");
    assert!(!asks(&h), "nothing was moved");
    assert_eq!(cells(&h), (4, 4));
    move_point(&mut h, 42);
    pick(&mut h, "5 x 5");
    assert!(asks(&h), "a moved point is an edit");
}

/// A control client's request, answered at once.
fn control(h: &mut H, method: &str, params: serde_json::Value) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(value) => value,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

/// An open question over an edited 3 x 3 grid that was asked for 4 x 4.
fn asked_for_four() -> (H, serde_json::Value) {
    let mut h = warping();
    pick(&mut h, "3 x 3");
    move_point(&mut h, 33);
    pick(&mut h, "4 x 4");
    let id = alerts::prompt_tagged::<warp_grid_prompt::WarpGridAsk>(h.state()).expect("the question is open").value().to_string();
    (h, json!(id))
}

/// OK over the control channel for a warp edited since the question opened is refused with the question left open, not
/// answered with a success that applied nothing.
#[test]
fn a_control_ok_for_a_changed_warp_is_refused_and_leaves_the_question_open() {
    let (mut h, id) = asked_for_four();
    move_point(&mut h, 0);
    let newer = mesh(&h);
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": "ok"}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(asks(&h), "the question stays open");
    assert_eq!(mesh(&h), newer, "the newer edit is kept");
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": "cancel"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!asks(&h), "Cancel still closes it");
    assert_eq!(mesh(&h), newer);
}

/// OK over the control channel is judged as `edit.transform.warpGrid` is when sent directly.
#[test]
fn a_control_ok_follows_the_automation_command_policy() {
    let (mut h, id) = asked_for_four();
    let edited = mesh(&h);
    h.state_mut().services.automation_command =
        Some(Box::new(|id, _| if id == "edit.transform.warpGrid" { Err(photocraft_engine::EngineError::Other("warp grids denied".into())) } else { Ok(()) }));
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": "ok"}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["error"], "warp grids denied");
    assert!(asks(&h), "the question stays open");
    assert_eq!(mesh(&h), edited, "nothing was replaced");
    let reply = control(&mut h, "ui.dialog.cancel", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!asks(&h));

    let (mut h, id) = asked_for_four();
    h.state_mut().services.automation_command = Some(Box::new(|_, _| Ok(())));
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": "ok"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!asks(&h));
    assert_eq!(cells(&h), (4, 4), "an allowed OK applies the grid");
}

/// The open Custom Grid Size dialog of an edited 4 x 4 grid, as the control channel names it.
fn custom_grid_open() -> (H, serde_json::Value) {
    let mut h = warping();
    pick(&mut h, "4 x 4");
    move_point(&mut h, 42);
    pick(&mut h, "Custom…");
    let id = h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(CUSTOM_GRID)).expect("the dialog").id;
    (h, json!(id.value().to_string()))
}

fn deny_grids(h: &mut H) {
    h.state_mut().services.automation_command =
        Some(Box::new(|id, _| if id == "edit.transform.warpGrid" { Err(photocraft_engine::EngineError::Other("warp grids denied".into())) } else { Ok(()) }));
}

/// Custom Grid Size is judged as `edit.transform.warpGrid` is, with the question shown or switched off, and its
/// refusal leaves the dialog open.
#[test]
fn a_control_custom_grid_follows_the_automation_command_policy() {
    for dismissed in [false, true] {
        let (mut h, id) = custom_grid_open();
        if dismissed {
            alerts::remember_skip(h.state_mut(), warp_grid_prompt::PREF);
        }
        let edited = mesh(&h);
        deny_grids(&mut h);
        let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
        assert_eq!(reply["ok"], false, "dismissed {dismissed}: {reply}");
        assert_eq!(reply["error"], "warp grids denied");
        assert!(!asks(&h));
        assert_eq!(mesh(&h), edited, "dismissed {dismissed}: the edits stay");
        let reply = control(&mut h, "ui.dialog.cancel", json!({"dialog": id}));
        assert_eq!(reply["ok"], true, "the dialog stayed open: {reply}");
    }
}

/// An allowed Custom Grid Size over an edited grid answers with the question it opened.
#[test]
fn a_control_custom_grid_names_the_question_it_opens() {
    let (mut h, id) = custom_grid_open();
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    let asked = alerts::prompt_tagged::<warp_grid_prompt::WarpGridAsk>(h.state()).expect("the question is open").value().to_string();
    assert_eq!(reply["result"]["dialog"], json!(asked), "{reply}");
}

/// A question set to Cancel and confirmed without a choice is a Cancel: neither the policy nor a changed warp refuses it.
#[test]
fn a_stored_cancel_confirmed_without_a_choice_cancels() {
    let (mut h, id) = asked_for_four();
    let edited = mesh(&h);
    assert_eq!(control(&mut h, "ui.dialog.set", json!({"dialog": id, "field": "choice", "value": "cancel"}))["ok"], true);
    deny_grids(&mut h);
    move_point(&mut h, 0);
    let newer = mesh(&h);
    assert_ne!(newer, edited);
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!asks(&h));
    assert_eq!(mesh(&h), newer);
}

/// A question that cannot open because another is open changes nothing and says so.
#[test]
fn a_grid_change_beside_an_open_question_is_refused() {
    let (mut h, _) = asked_for_four();
    let before = mesh(&h);
    let result = super::change_grid(h.state_mut(), 5, 5);
    assert!(result.is_err());
    assert_eq!(mesh(&h), before);
}

/// OK in Custom Grid Size is refused before the dialog closes when the question it needs cannot open, so the size is
/// neither dropped nor answered with a success.
#[test]
fn a_control_custom_grid_beside_an_open_question_is_refused_and_stays_open() {
    let (mut h, id) = custom_grid_open();
    let edited = mesh(&h);
    alerts::open_prompt(h.state_mut(), StandardPrompt::custom("Another question".to_owned())).expect("no question is open yet");
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["error"], "Answer the open question first.");
    assert!(!asks(&h));
    assert_eq!(mesh(&h), edited);
    let still_open = h.state().framework.dialogs.open_dialogs().into_iter().any(|d| d.key.as_deref() == Some(CUSTOM_GRID));
    assert!(still_open, "the dialog stays open");

    // With the box ticked nothing needs asking, so the open question does not hold the size back.
    alerts::remember_skip(h.state_mut(), warp_grid_prompt::PREF);
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(cells(&h), (3, 3));
}

/// A stored warp on a turned smart object opens over its upright box: its moved points are edits, and OK starts from
/// the flat grid over that box (#27072).
#[test]
fn a_stored_edited_grid_under_a_rotation_asks_and_starts_flat_over_its_box() {
    let mut h = boxed(true);
    crate::transform_tool::cancel(h.state_mut());
    h.state_mut().run("edit.transform", json!({"rotate": 30})).unwrap();
    h.run_steps(4);
    invoke(&mut h, "edit.transform.warp");
    let flat = mesh(&h);
    pick(&mut h, "3 x 3");
    move_point(&mut h, 33);
    let edited = mesh(&h);
    crate::transform_tool::commit(h.state_mut());
    h.run_steps(8);
    invoke(&mut h, "edit.transform.warp");
    assert_eq!(cells(&h), (3, 3), "the grid opens as it was left");
    assert!(apart(&mesh(&h), &edited) < 5.0);
    pick(&mut h, "4 x 4");
    press(&mut h, "OK");
    assert_eq!(cells(&h), (4, 4));
    assert!(apart(&mesh(&h), &flat) < 1e-6, "flat over the box it opened on");
}

/// The control points where the canvas shows them, with the arrow keys' move.
fn shown(h: &H) -> BezierMesh {
    h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("still warping").applied().to_mesh(1, 1)
}

/// Arrow keys that moved the whole warp (#27831) are no edit of its grid: another size asks nothing and keeps the move,
/// also after a box mode held the warp. A moved point still asks, and OK keeps the move.
#[test]
fn an_arrow_move_is_no_edit_and_stays() {
    for held in [false, true] {
        let mut h = warping();
        let flat = mesh(&h);
        pick(&mut h, "3 x 3");
        crate::transform_tool::nudge_warp(h.state_mut(), craft::behavior::kurbo::Vec2::new(30.0, 10.0), 0.0);
        h.run_steps(2);
        let moved = flat.map_points(|p| [p[0] + 30.0, p[1] + 10.0]);
        assert!(apart(&shown(&h), &moved) < 1e-6);
        if held {
            invoke(&mut h, "edit.transform.rotate");
            invoke(&mut h, "edit.transform.warp");
            assert!(apart(&shown(&h), &moved) < 1e-6, "Warp mode goes on with the moved warp");
        }
        pick(&mut h, "4 x 4");
        assert!(!asks(&h), "held: {held}");
        assert_eq!(cells(&h), (4, 4));
        assert!(apart(&shown(&h), &moved) < 1e-6, "held: {held}");
        move_point(&mut h, 42);
        pick(&mut h, "5 x 5");
        assert!(asks(&h), "held: {held}");
        press(&mut h, "OK");
        assert_eq!(cells(&h), (5, 5));
        assert!(apart(&shown(&h), &moved) < 1e-6, "held: {held}");
    }
}
