//! #27835: another grid size for a Warp grid whose points were moved asks first. OK starts from the flat grid, Cancel
//! keeps the edit. A flat grid, an edited Default grid and a preset style change unasked and keep their shape. Driven
//! through the window, where the Grid menu and the question's buttons are clicked, and over the control channel.

use craft::ui::dialog::{DialogId, StackDialog as _, StandardPrompt};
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
fn an_edited_grid_asks_until_the_box_is_ticked_and_ok_starts_flat_in_one_step() {
    let mut h = warping();
    let flat = mesh(&h);
    pick(&mut h, "3 x 3");
    assert!(!asks(&h), "a flat grid changes at once");
    move_point(&mut h, 33);
    let edited = mesh(&h);
    pick(&mut h, "4 x 4");
    assert_eq!(mesh(&h), edited, "nothing changes before the answer");
    press(&mut h, "Cancel");
    assert_eq!(mesh(&h), edited, "Cancel keeps the edit and the grid");
    pick(&mut h, "4 x 4");
    press(&mut h, "OK");
    assert_eq!(cells(&h), (4, 4));
    assert!(apart(&mesh(&h), &flat) < 1e-6, "the new grid is flat");
    assert!(h.state_mut().ui.transform.as_mut().unwrap().session.undo());
    assert_eq!(mesh(&h), edited, "one step of the session");

    pick(&mut h, "4 x 4");
    let ctx = h.ctx.clone();
    let prompt = h.state_mut().framework.dialogs.get_mut::<StandardPrompt>().expect("the question");
    assert_eq!(prompt.json_fields().unwrap()["skip"], json!(false), "the box starts unticked");
    prompt.set_json_field(&ctx, "skip", json!(true)).unwrap();
    press(&mut h, "OK");
    assert_eq!(cells(&h), (4, 4));
    move_point(&mut h, 42);
    pick(&mut h, "5 x 5");
    assert!(!asks(&h), "a ticked box goes ahead unasked");
    assert_eq!(cells(&h), (5, 5));
    assert!(apart(&mesh(&h), &flat) < 1e-6);
}

#[test]
fn an_edited_default_grid_and_a_preset_keep_their_shape_unasked() {
    let mut h = warping();
    let flat = mesh(&h);
    move_point(&mut h, 0);
    let edited = mesh(&h);
    pick(&mut h, "3 x 3");
    assert!(!asks(&h));
    assert_eq!(cells(&h), (3, 3));
    assert!(apart(&mesh(&h), &edited) < 1e-6, "the moved corner stays");

    let bounds = warp(&h).bounds;
    crate::transform_tool::warp::set_warp(h.state_mut(), Warp { style: WarpStyle::Arc, bend: 50.0, ..Warp::none(bounds) });
    h.run_steps(2);
    let arc = mesh(&h);
    pick(&mut h, "4 x 4");
    assert!(!asks(&h));
    assert_eq!((warp(&h).style, cells(&h)), (WarpStyle::Custom, (4, 4)));
    // The grid follows the arc closely, not to the last digit; a lost arc is more than 10 px off.
    assert!(apart(&arc, &flat) > 10.0 && apart(&mesh(&h), &arc) < 5.0, "the arc stays");
}

/// A box scaled before Warp: its flat grid is the scaled box, neither an edit nor lost with the edits.
#[test]
fn a_flat_grid_stays_where_the_box_put_it() {
    let mut h = boxed(false);
    for smart in [false, true] {
        if smart {
            crate::transform_tool::cancel(h.state_mut());
            h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            h.run_steps(4);
            invoke(&mut h, "edit.freeTransform");
        }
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

/// The open question's id, as the control channel names it.
fn question(h: &H) -> serde_json::Value {
    json!(alerts::prompt_tagged::<warp_grid_prompt::WarpGridAsk>(h.state()).expect("the question is open").value().to_string())
}

/// Picks Custom… and returns the id of the Custom Grid Size dialog it opened, as the control channel names it.
fn custom_grid(h: &mut H) -> serde_json::Value {
    pick(h, "Custom…");
    json!(custom_grid_id(h).expect("the dialog").value().to_string())
}

fn custom_grid_id(h: &H) -> Option<DialogId> {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(CUSTOM_GRID)).map(|d| d.id)
}

/// OK over the control channel is judged as `edit.transform.warpGrid` is when sent directly, and is refused for a warp
/// edited since the question opened. Each refusal leaves the question open instead of answering with a success that
/// applied nothing. Neither holds back a Cancel, also one that was set before and is confirmed without a choice.
#[test]
fn a_refused_control_ok_leaves_the_question_open_and_a_cancel_is_never_refused() {
    let mut h = warping();
    pick(&mut h, "3 x 3");
    move_point(&mut h, 33);
    let edited = mesh(&h);
    pick(&mut h, "4 x 4");
    let id = question(&h);
    assert!(super::change_grid(h.state_mut(), 5, 5).is_err(), "a change that cannot ask says so");
    policy(&mut h, true);
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": "ok"}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["error"], "warp grids denied");
    assert!(asks(&h), "the question stays open");
    assert_eq!(mesh(&h), edited, "nothing was replaced");
    let reply = control(&mut h, "ui.dialog.cancel", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!asks(&h));

    h.state_mut().services.automation_command = None;
    h.run_steps(4);
    pick(&mut h, "4 x 4");
    let id = question(&h);
    move_point(&mut h, 0);
    let newer = mesh(&h);
    assert_ne!(newer, edited);
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": "ok"}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(reply["error"], "The warp changed before its grid could be changed.");
    assert!(asks(&h), "the question stays open");
    policy(&mut h, true);
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": "cancel"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!asks(&h), "Cancel closes it");
    assert_eq!(mesh(&h), newer, "the newer edit is kept");
    h.run_steps(4);

    pick(&mut h, "4 x 4");
    let id = question(&h);
    move_point(&mut h, 5);
    let newer = mesh(&h);
    assert_eq!(control(&mut h, "ui.dialog.set", json!({"dialog": id, "field": "choice", "value": "cancel"}))["ok"], true);
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!asks(&h), "Cancel closes it");
    assert_eq!(mesh(&h), newer);

    policy(&mut h, false);
    h.run_steps(4);
    pick(&mut h, "4 x 4");
    let id = question(&h);
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id, "choice": "ok"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!asks(&h));
    assert_eq!(cells(&h), (4, 4), "an allowed OK applies the grid");
}

/// An automation policy that refuses `edit.transform.warpGrid`, or one that allows every command.
fn policy(h: &mut H, denies_grids: bool) {
    h.state_mut().services.automation_command = Some(Box::new(move |id, _| {
        if denies_grids && id == "edit.transform.warpGrid" { Err(photocraft_engine::EngineError::Other("warp grids denied".into())) } else { Ok(()) }
    }));
}

/// OK in Custom Grid Size over an edited grid asks too, and the control channel's answer names the question. It is
/// refused with the dialog left open when the policy denies `edit.transform.warpGrid` or the question cannot open, so
/// the size is neither dropped nor answered with a success. With the question switched off only the policy counts.
#[test]
fn a_control_custom_grid_asks_or_is_refused_with_the_dialog_left_open() {
    let mut h = warping();
    let flat = mesh(&h);
    pick(&mut h, "4 x 4");
    move_point(&mut h, 42);
    let edited = mesh(&h);
    let id = custom_grid(&mut h);
    let refused = |h: &mut H, id: &serde_json::Value, error: &str| {
        let before = mesh(h);
        let reply = control(h, "ui.dialog.confirm", json!({"dialog": id}));
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(reply["error"], error);
        assert!(!asks(h));
        assert_eq!(mesh(h), before, "the edits stay");
        assert!(custom_grid_id(h).is_some(), "the dialog stays open");
    };
    policy(&mut h, true);
    refused(&mut h, &id, "warp grids denied");
    h.state_mut().services.automation_command = None;
    let other = alerts::open_prompt(h.state_mut(), StandardPrompt::custom("Another question".to_owned())).expect("no question is open yet");
    refused(&mut h, &id, "Answer the open question first.");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, other);
    h.run_steps(4);

    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["result"]["dialog"], question(&h), "{reply}");
    h.run_steps(4);
    assert_eq!(mesh(&h), edited);
    press(&mut h, "OK");
    assert_eq!(cells(&h), (3, 3));
    assert!(apart(&mesh(&h), &flat) < 1e-6);

    move_point(&mut h, 33);
    let id = custom_grid(&mut h);
    assert_eq!(control(&mut h, "ui.dialog.set", json!({"dialog": id, "field": "columns", "value": 5}))["ok"], true);
    alerts::remember_skip(h.state_mut(), warp_grid_prompt::PREF);
    policy(&mut h, true);
    refused(&mut h, &id, "warp grids denied");
    policy(&mut h, false);
    // Nothing needs asking now, so another open question does not hold the size back.
    alerts::open_prompt(h.state_mut(), StandardPrompt::custom("Another question".to_owned())).expect("no question is open yet");
    let reply = control(&mut h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(cells(&h), (5, 3));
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
    let mut h = warping();
    let flat = mesh(&h);
    pick(&mut h, "3 x 3");
    crate::transform_tool::nudge_warp(h.state_mut(), craft::behavior::kurbo::Vec2::new(30.0, 10.0), 0.0);
    h.run_steps(2);
    let moved = flat.map_points(|p| [p[0] + 30.0, p[1] + 10.0]);
    assert!(apart(&shown(&h), &moved) < 1e-6);
    let unasked = |h: &mut H, row: &str, now: (usize, usize)| {
        pick(h, row);
        assert!(!asks(h), "{row}");
        assert_eq!(cells(h), now);
        assert!(apart(&shown(h), &moved) < 1e-6, "{row}");
    };
    unasked(&mut h, "4 x 4", (4, 4));
    invoke(&mut h, "edit.transform.rotate");
    invoke(&mut h, "edit.transform.warp");
    assert!(apart(&shown(&h), &moved) < 1e-6, "Warp mode goes on with the moved warp");
    unasked(&mut h, "3 x 3", (3, 3));
    move_point(&mut h, 33);
    pick(&mut h, "5 x 5");
    press(&mut h, "OK");
    assert_eq!(cells(&h), (5, 5));
    assert!(apart(&shown(&h), &moved) < 1e-6);
}
