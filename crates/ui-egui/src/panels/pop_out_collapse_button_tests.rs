//! #27839: a panel opened from its icon has a double arrow that collapses it back to the icon.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services};

fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    let at = h.get_by_role_and_label(Role::Button, label).rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(12);
}

/// The button closes the pop-out while the workspace is locked, and the layout stays as it was.
#[test]
fn the_double_arrow_collapses_a_pop_out_in_a_locked_workspace() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), Services::default()));
    h.state_mut().run("file.new", serde_json::json!({"width": 400, "height": 300})).expect("the panels show with a document");
    h.run_steps(8);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "workspace.lock", serde_json::json!({})).unwrap();
    assert!(h.state().workspaces.set.locked);
    let before = h.state().ui.docking.layout().clone();

    click(&mut h, "Navigator");
    assert_eq!(h.state().ui.flyout.as_deref(), Some("navigator"), "the icon opens its panel");
    click(&mut h, "Collapse panel to icon");
    assert_eq!(h.state().ui.flyout, None, "the button closes it");
    assert_eq!(*h.state().ui.docking.layout(), before, "the column stays as it was");
}
