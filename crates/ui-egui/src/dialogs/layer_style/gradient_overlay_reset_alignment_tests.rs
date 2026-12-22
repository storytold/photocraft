//! #14904: the Gradient Overlay page's Reset Alignment, right of the Angle field, puts a gradient dragged on the image
//! back in the centre and leaves every other value as it was. The drag goes through the dialog tool's entry point
//! (`canvas_input::drag_gradient`), the click through the page, and the result through OK onto the layer.
use craft::imaging::layer_style::{EffectId, EffectKind, StyleValue};
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::Effect;
use photocraft_doc::effects::Gradient;
use serde_json::json;

use super::open;
use super::tests::{draft, first_of, harness, ok};
use crate::PhotocraftApp;
use crate::dialogs::canvas_input;

const RESET: &str = "Reset Alignment";

/// A 200 x 150 document whose filled layer has a Gradient Overlay away from its factory values in everything the
/// reset has to keep, open on the Gradient Overlay page.
fn overlay() -> (Box<PhotocraftApp>, DialogId, EffectId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
    app.run("layer.layerStyle.gradientOverlay", json!({"angle": -90, "scale": 150, "style": "radial", "reverse": true})).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let fx = first_of(&app, id, EffectKind::GradientOverlay);
    (app, id, fx)
}

/// The drag on the image the measurement used: +50, +30 px, pressed and moved as the dialog tool does.
fn drag(app: &mut PhotocraftApp) {
    assert!(canvas_input::drag_gradient(app, [100.0, 75.0], [0.0, 0.0]), "the Gradient Overlay page takes the press");
    assert!(canvas_input::drag_gradient(app, [100.0, 75.0], [50.0, 30.0]), "and the drag");
}

fn offset(app: &PhotocraftApp, id: DialogId, fx: EffectId) -> Option<StyleValue> {
    draft(app, id).style.effect(fx).and_then(|e| e.params.get("offset").cloned())
}

fn click_reset(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    h.get_by_role_and_label(Role::Button, RESET).click();
    h.run_steps(4);
}

/// The layer's Gradient Overlay gradient.
fn layer_gradient(app: &PhotocraftApp) -> Gradient {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    layer
        .effects
        .items
        .iter()
        .find_map(|e| match e {
            Effect::GradientOverlay { gradient, .. } => Some(gradient.clone()),
            _ => None,
        })
        .expect("the layer keeps its Gradient Overlay")
}

/// Done when: the page shows Reset Alignment right of the Angle field, on its row.
#[test]
fn reset_alignment_sits_right_of_the_angle_field() {
    let (app, _, _) = overlay();
    let h = harness(app);
    let reset = h.get_by_role_and_label(Role::Button, RESET);
    assert!(!reset.accesskit_node().is_disabled(), "the button is enabled with the gradient centred");
    let button = reset.rect();
    let angle = h
        .query_all_by_label("Angle")
        .map(|node| node.rect())
        .find(|r| r.center().y > button.top() && r.center().y < button.bottom() && r.right() <= button.left())
        .expect("an Angle control on the button's row, left of it");
    assert!(angle.right() <= button.left(), "Reset Alignment is right of Angle");
}

/// Done when: after a drag on the image, a click sets the offset back to 0 / 0 and the preview's gradient is centred
/// again; angle, scale, style, reverse, method and colours stay as they were, and OK stores the centred gradient.
#[test]
fn a_click_after_a_canvas_drag_centres_the_gradient_and_keeps_the_rest() {
    let (mut app, id, fx) = overlay();
    let opened = layer_gradient(&app);
    drag(&mut app);
    match offset(&app, id, fx) {
        Some(StyleValue::Point([x, y])) => assert!(x > 0.0 && y > 0.0, "the drag right and down moved the centre: {x}, {y}"),
        other => panic!("the drag stores a point offset, got {other:?}"),
    }
    let dragged = draft(&app, id).style.effect(fx).unwrap().params.clone();
    let mut h = harness(app);
    click_reset(&mut h);
    let after = draft(h.state(), id).style.effect(fx).unwrap().params.clone();
    assert_eq!(after.get("offset"), Some(&StyleValue::Point([0.0, 0.0])), "the offset is back at the centre");
    for (key, value) in &dragged.0 {
        if key != "offset" {
            assert_eq!(after.get(key), Some(value), "{key} is unchanged by the reset");
        }
    }
    let (preview, _) = super::preview_document(h.state()).expect("the dialog previews its draft");
    let centred = preview
        .layers
        .iter()
        .flat_map(|l| l.effects.items.iter())
        .find_map(|e| match e {
            Effect::GradientOverlay { gradient, .. } => Some(gradient.offset),
            _ => None,
        })
        .expect("the preview paints the Gradient Overlay");
    assert_eq!(centred, (0.0, 0.0), "the preview paints the centred gradient");
    ok(h.state_mut(), id);
    let stored = layer_gradient(h.state());
    assert_eq!(stored.offset, (0.0, 0.0), "OK stores the centred gradient");
    assert_eq!(
        (stored.angle, stored.scale, stored.style, stored.reverse, &stored.stops),
        (opened.angle, opened.scale, opened.style, opened.reverse, &opened.stops),
        "angle, scale, style, reverse and colours are the ones the layer had"
    );
}

/// Done when: a click with no offset set changes nothing.
#[test]
fn a_click_on_a_centred_gradient_changes_nothing() {
    let (app, id, fx) = overlay();
    let before = draft(&app, id).style.clone();
    let doc_before = layer_gradient(&app);
    let mut h = harness(app);
    click_reset(&mut h);
    assert_eq!(draft(h.state(), id).style, before, "the draft is unchanged");
    assert_eq!(offset(h.state(), id, fx), before.effect(fx).and_then(|e| e.params.get("offset").cloned()), "no offset is written");
    ok(h.state_mut(), id);
    assert_eq!(layer_gradient(h.state()), doc_before, "OK leaves the layer's gradient as it was");
}
