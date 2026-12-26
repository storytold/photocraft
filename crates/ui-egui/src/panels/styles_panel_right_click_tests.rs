//! The Styles context menu selects its target without applying its effects (#32119).

use super::*;

#[test]
fn a_right_click_changes_the_delete_target_but_not_the_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "transparent"})).unwrap();
    app.ui.presets_ui.selected.insert(STYLES.id.into(), "Outer Glow".into());
    let before = app.session.active().unwrap().history.current_id();
    let ctx = app.ctx().clone();
    let click = egui::Event::PointerButton { pos: egui::Pos2::ZERO, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE };
    ctx.begin_pass(egui::RawInput { events: vec![click], ..Default::default() });
    let key = PresetKey::Item("Inner Shadow".into());
    let change = PresetEvent::Selection(SelectionChange::Set(vec![key.clone()]));
    apply(&mut app, &ctx, STYLES, &[], &[], vec![change]);
    ctx.end_pass().textures_delta.clear();
    assert_eq!(app.session.active().unwrap().history.current_id(), before);
    let selected = app.ui.presets_ui.selected.get(STYLES.id).map(String::as_str);
    assert_eq!(selected, Some("Inner Shadow"));
    let footer = PresetEvent::Footer(PresetFooterEvent::Delete);
    assert_eq!(act(STYLES, &footer, &[], selected), act(STYLES, &PresetEvent::Delete(key), &[], None));
}
