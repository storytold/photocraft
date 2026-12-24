//! #29715: Edit Selected Guides stays available while View > Show > Guides hides the guides, and
//! changing the guide shows them again.

use craft::ui::dialog::DialogId;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::canvas::{ToolEvent, testing, tool_event};
use crate::guide_select;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const EDIT: &str = "view.editSelectedGuides";
const CLEAR: &str = "view.clearSelectedGuides";
const SHOW: &str = "view.show.guides";

/// A vertical guide at 50, selected by a click, in a harness that runs the dialogs.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 50})).unwrap();
    click(&mut app);
    assert_eq!(guide_select::selected(&app), Some((true, 0)));
    Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app)
}

fn click(app: &mut PhotocraftApp) {
    tool_event(app, ToolEvent::Down { x: 50.0, y: 70.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 50.0, y: 70.0 }, Modifiers::NONE);
}

fn invoke(h: &mut H, id: &str) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({}))
}

fn enabled(h: &H, id: &str) -> bool {
    let rows = crate::menus::menu_rows(h.state());
    crate::menus::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

fn open(h: &mut H) -> DialogId {
    let id = crate::new_guide_ui::open_edit(h.state_mut()).unwrap();
    h.run_steps(3);
    id
}

fn confirm(h: &mut H, id: DialogId) {
    assert!(crate::dialogs::testing::confirm(h.state_mut(), id).is_ok());
    h.run_steps(3);
}

fn vertical(h: &H) -> Vec<f64> {
    h.state().session.active().unwrap().doc.guides.vertical.clone()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn a_change_moves_the_hidden_guide_and_shows_the_guides() {
    let mut h = harness();
    invoke(&mut h, SHOW).unwrap();
    assert!(!h.state().active_show().guides);
    assert!(enabled(&h, EDIT) && !enabled(&h, CLEAR));
    let before = steps(&h);

    let id = open(&mut h);
    confirm(&mut h, id);
    assert!(!h.state().active_show().guides && steps(&h) == before, "OK without a change leaves them hidden");
    let id = open(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(3);
    assert!(!h.state().active_show().guides && steps(&h) == before, "and so does Cancel");

    let id = open(&mut h);
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "position", json!(80.0)).unwrap();
    h.run_steps(3);
    confirm(&mut h, id);
    assert_eq!((vertical(&h), steps(&h)), (vec![80.0], before + 1));
    assert!(h.state().active_show().guides, "the guides show again");
    assert_eq!(guide_select::selected(h.state()), Some((true, 0)));
}

/// View > Show > Canvas Guides hides them too, with Guides still on for the artboards.
#[test]
fn a_change_shows_the_guides_that_canvas_guides_hides() {
    let mut h = harness();
    invoke(&mut h, "view.show.canvasGuides").unwrap();
    assert!(h.state().active_show().guides && guide_select::selected(h.state()).is_none(), "hidden by Canvas Guides alone");
    let id = open(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "position", json!(80.0)).unwrap();
    h.run_steps(3);
    confirm(&mut h, id);
    assert_eq!(vertical(&h), [80.0]);
    assert_eq!(guide_select::selected(h.state()), Some((true, 0)), "shown and selected again");
}

#[test]
fn hidden_guides_take_no_click_or_key_and_a_lock_greys_the_entry() {
    let mut h = harness();
    invoke(&mut h, SHOW).unwrap();
    testing::key(h.state_mut(), Key::Delete, Modifiers::NONE);
    assert_eq!(vertical(&h), [50.0], "Delete leaves the hidden guide");
    guide_select::clear(h.state_mut());
    click(h.state_mut());
    assert!(!enabled(&h, EDIT), "a click selects no hidden guide");

    for id in ["view.lockGuides", "view.extras"] {
        let mut h = harness();
        invoke(&mut h, SHOW).unwrap();
        invoke(&mut h, id).unwrap();
        assert!(!enabled(&h, EDIT), "{id}");
    }
}
