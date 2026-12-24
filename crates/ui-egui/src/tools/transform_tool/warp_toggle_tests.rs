//! #27785: the options bar's button that switches Warp back to Free Transform threw the warp away. It stays with the
//! box now: it is still shown, the commit applies both as one "Free Transform" step, and Warp mode goes on with it.
//! Driven through the window with clicks on the button.

use craft::draw::ui::transform::{TransformEdit, TransformPhase};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_geom::Rect;
use photocraft_geom::warp::{Warp, WarpStyle};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::SessionWarp;
use crate::transform_tool::{commit, held_warp};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole window with Free Transform open over a 200 x 150 block at (150,120), after `prepare`.
fn transforming(prepare: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 500, "height": 400})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 150, "y": 120, "width": 200, "height": 150})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        prepare(&mut app);
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "the box is open: {}", h.state().ui.status);
    h
}

/// Clicks the bar's button between Free Transform and Warp.
fn click_toggle(h: &mut H) {
    let at = h.query_all_by_label("Switch between free transform and warp modes").find(|n| n.accesskit_node().role() == Role::Button).expect("the button");
    let at = at.rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn session_warp(h: &H) -> Option<Warp> {
    h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).map(|w| w.warp.clone())
}

fn held(h: &H) -> Option<Warp> {
    held_warp(h.state().ui.transform.as_ref()?, h.state().transform_preview.as_ref()?)
}

/// Arc on the open warp, over the frame the session gave it.
fn bend(h: &mut H) -> Warp {
    let session = &mut h.state_mut().ui.transform.as_mut().unwrap().session;
    let open = session.warp().expect("Warp mode").clone();
    let bent = Warp { style: WarpStyle::Arc, bend: 50.0, mesh: None, ..open.warp };
    let next = SessionWarp::new(bent.clone(), false);
    session.apply(TransformEdit::Warp(if open.stored { next.stored() } else { next }), 0.0);
    session.settle(0.0, false);
    h.run_steps(2);
    bent
}

fn scale(h: &mut H, k: f64) {
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(k, k));
    h.run_steps(2);
}

fn steps(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

/// Applies the box: the steps it added, and where the layer's pixels are.
fn apply(h: &mut H) -> (Vec<String>, Rect) {
    let before = steps(h).len();
    commit(h.state_mut());
    h.run_steps(2);
    assert!(h.state().ui.transform.is_none(), "applied: {}", h.state().ui.status);
    (steps(h)[before..].to_vec(), painted(h))
}

/// The document's area with the block's red.
fn painted(h: &H) -> Rect {
    let doc = &h.state().session.active().unwrap().doc;
    let image = photocraft_compose::render(doc, Rect::new(0, 0, 500, 400));
    (0..400)
        .flat_map(|y| (0..500).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let p = image.get(x, y);
            p[3] > 0.5 && p[0] - p[1] > 0.3
        })
        .fold(Rect::EMPTY, |area, (x, y)| area.union(&Rect::new(x, y, x + 1, y + 1)))
}

fn near(a: Rect, b: Rect) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(p, q)| (p - q).abs() <= 2)
}

fn smart(app: &mut PhotocraftApp) {
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
}

/// The warp survives the toggle, moves with the box, and the commit gives what Warp mode's own commit gives.
fn keeps_the_warp(prepare: fn(&mut PhotocraftApp)) -> Vec<String> {
    // The box alone, and the same scale with the warp applied from Warp mode.
    let mut flat = transforming(prepare);
    scale(&mut flat, 1.2);
    let (_, flat) = apply(&mut flat);
    let mut h = transforming(prepare);
    click_toggle(&mut h);
    let bent = bend(&mut h);
    click_toggle(&mut h);
    assert_eq!(h.state().ui.transform.as_ref().map(|t| t.session.phase()), Some(TransformPhase::Box), "the box is back");
    assert_eq!(held(&h), Some(bent.clone()), "with the warp still shown");
    click_toggle(&mut h);
    assert_eq!(session_warp(&h), Some(bent), "Warp mode goes on with the same warp");
    click_toggle(&mut h);
    scale(&mut h, 1.2);
    click_toggle(&mut h);
    assert!(session_warp(&h).is_some(), "and after a scale");
    let (_, in_warp) = apply(&mut h);

    let mut h = transforming(prepare);
    click_toggle(&mut h);
    bend(&mut h);
    click_toggle(&mut h);
    scale(&mut h, 1.2);
    let (names, from_box) = apply(&mut h);
    assert!(near(from_box, in_warp), "the box applies the warp as Warp mode does: {from_box:?} vs {in_warp:?}");
    assert!(!near(from_box, flat), "the warp is in the result, not only the scale: {from_box:?} vs {flat:?}");
    assert!(from_box.width() > 220, "and the scale is too: {from_box:?}");
    names
}

#[test]
fn a_pixel_layer_keeps_its_warp() {
    assert_eq!(keeps_the_warp(|_| {}), ["Free Transform"], "one step");
}

/// A smart object's box is over its source, Warp over the document.
#[test]
fn a_smart_object_keeps_its_warp() {
    assert_eq!(keeps_the_warp(smart), ["Free Transform"], "one step");
}

/// Scaled before Warp mode, the box still names the step (measured in the reference application).
#[test]
fn a_scale_before_the_warp_is_one_free_transform_step() {
    let mut h = transforming(|_| {});
    scale(&mut h, 1.2);
    click_toggle(&mut h);
    bend(&mut h);
    click_toggle(&mut h);
    assert!(held(&h).is_some());
    assert_eq!(apply(&mut h).0, ["Free Transform"]);
}

/// A grid nobody bent is no warp, also over a smart object whose box was moved first.
#[test]
fn a_flat_grid_leaves_only_the_box() {
    let mut h = transforming(|_| {});
    click_toggle(&mut h);
    click_toggle(&mut h);
    assert!(held(&h).is_none());
    assert!(apply(&mut h).0.is_empty(), "nothing changed, so no step");

    let mut h = transforming(smart);
    scale(&mut h, 1.2);
    click_toggle(&mut h);
    click_toggle(&mut h);
    assert!(held(&h).is_none());
}

/// Editing a smart object's stored warp first leaves nothing behind that a later warp on the moved box would be taken
/// for: that one is kept, over the box's own picture.
#[test]
fn a_warp_made_after_editing_a_stored_one_is_kept() {
    let mut h = transforming(|app| {
        smart(app);
        app.run("layer.smartObjects.warp", json!({"style": "flag", "bend": 40, "rect": [150, 120, 350, 270]})).unwrap();
    });
    let texels = |h: &H| h.state().transform_preview.as_ref().unwrap().textures.size();
    let of_box = texels(&h);
    click_toggle(&mut h);
    assert_eq!(session_warp(&h).map(|w| w.style), Some(WarpStyle::Flag), "the stored warp is edited");
    assert_ne!(texels(&h), of_box, "over the source without it");
    click_toggle(&mut h);
    scale(&mut h, 1.2);
    click_toggle(&mut h);
    let bent = bend(&mut h);
    click_toggle(&mut h);
    assert_eq!(held(&h), Some(bent), "the new warp stays with the box");
    assert_eq!(texels(&h), of_box, "over the box's picture");
}
