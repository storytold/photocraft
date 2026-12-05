use craft::ui::runtime::drag;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Fill, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn drag_gradient(h: &mut AppHarness, to: Pos2) -> bool {
    let from = h.get_by_label("Black, White").rect().center();
    let started = drag::started(&h.ctx);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=4 {
        h.event(Event::PointerMoved(from.lerp(to, step as f32 / 4.0)));
        h.run_steps(1);
    }
    h.run_steps(1);
    assert!(drag::started(&h.ctx) > started, "the preset started a framework drag");
    let accepted = matches!(drag::mark(&h.ctx), Some(drag::DropMark::Into(rect)) if rect.contains(to));
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    accepted
}

#[test]
fn gradient_drop_hits_the_layer_under_the_pointer_and_ignores_pasteboard() -> Result<(), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 64, "background": "white"}))?;
    let hit = app.run("layer.new.layer", json!({"name": "Drop target"}))?;
    let hit = LayerId(hit["layer"].as_u64().unwrap());
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"}))?;
    let active = app.run("layer.new.layer", json!({"name": "Above, clear"}))?;
    let active = LayerId(active["layer"].as_u64().unwrap());
    app.ui.panels.context_task_bar = false;
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.gradients", json!({"show": true}))?;
    h.run_steps(6);
    let to = crate::canvas::testing::to_screen(h.state(), [32.0, 24.0]);
    let before = h.state().session.active().unwrap();
    assert_eq!(before.doc.layers.len(), 3, "the Background and two pixel layers are present before dragging");
    let history_before_drag = before.history.past_len();
    let target = photocraft_engine::pick_cmds::gradient_drop_target(&before.doc, 32, 24);
    assert_eq!(target, Some(hit), "the opaque pixel layer is the hit target");
    assert_eq!(
        super::panel_act(
            h.state(),
            super::GRADIENTS,
            &super::PresetEvent::drop_at(super::PresetKey::Item("Black, White".into()), to, craft::keymap::Mods::default()),
        ),
        Some(super::Act::Run("gradient.presets.apply".into(), json!({"preset": "Black, White", "layer": hit.0}))),
        "the real drop coordinates dispatch the expected command",
    );
    assert!(drag_gradient(&mut h, to), "the canvas accepts this preset while the drag is held");

    let state = h.state().session.active().unwrap();
    assert_eq!(state.doc.layers.len(), 4, "one fill between the hit layer and the old active layer; status: {}", h.state().ui.status);
    let [_, base, fill, still_present] = state.doc.layers.as_slice() else { return Err("expected four layers after the drop".into()) };
    assert_eq!(base.id, hit);
    assert_eq!(still_present.id, active);
    assert!(fill.clipped && matches!(fill.content, LayerContent::Fill(Fill::Gradient { .. })));
    let before = state.history.past_len();
    assert_eq!(before, history_before_drag + 1, "the drop adds one history step");
    let outside = crate::canvas::testing::to_screen(h.state(), [-14.0, 24.0]);
    drag_gradient(&mut h, outside);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before);
    Ok(())
}
