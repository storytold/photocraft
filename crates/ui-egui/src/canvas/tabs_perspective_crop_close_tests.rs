use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::canvas::testing::to_screen;
use crate::perspective_crop_ui;
use crate::{PhotocraftApp, Tool};

type App = Harness<'static, Box<PhotocraftApp>>;

/// The documents alone, in one tab bar or `tiled`; the active one has unsaved changes.
fn two_documents(tiled: bool) -> Result<App, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["Reference.psd", "Edited.psd"] {
        app.run("file.new", json!({"width": 400, "height": 300, "name": name}))?;
    }
    app.run("layer.new.layer", json!({"name": "Retouch"}))?;
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.extras.snap = false;
    let mut h = crate::canvas::testing::documents_window(app, vec2(1100.0, 800.0));
    if tiled {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.tile", json!({}))?;
        h.run_steps(6);
    }
    assert!(h.state().session.active().is_some_and(|doc| doc.doc.name == "Edited.psd" && doc.is_dirty()));
    Ok(h)
}

fn point(h: &mut App, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
}

fn press(h: &mut App, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn click(h: &mut App, at: Pos2) {
    point(h, at);
    press(h, at, true);
    press(h, at, false);
    h.run_steps(3);
}

fn draw_quad(h: &mut App) {
    let from = to_screen(h.state(), [40.0, 30.0]);
    let to = to_screen(h.state(), [360.0, 270.0]);
    point(h, from);
    press(h, from, true);
    point(h, to);
    press(h, to, false);
    h.run_steps(2);
    assert!(perspective_crop_ui::quad(h.state()).is_some());
}

fn click_close(h: &mut App, name: &str, tiled: bool) -> Result<(), String> {
    let label = format!("Close {name}");
    let canvas = h.state().last_canvas_rect;
    let at = h
        .query_all_by_role(Role::Button)
        .filter(|node| node.accesskit_node().label().is_some_and(|text| text.starts_with(label.as_str())))
        .map(|node| node.rect().center())
        .find(|at| canvas.contains(*at) == tiled)
        .ok_or_else(|| format!("Missing {label} button for tiled={tiled}"))?;
    click(h, at);
    Ok(())
}

/// Draws a quad on the dirty document and closes that document: nothing changes.
fn close_is_refused_with_a_quad(h: &mut App, tiled: bool) -> Result<(), String> {
    draw_quad(h);
    let quad = perspective_crop_ui::quad(h.state());
    let active = h.state().session.active().map(|doc| doc.doc.id);
    click_close(h, "Edited.psd", tiled)?;
    assert!(h.state().discard.is_none(), "close opened a save prompt for tiled={tiled}");
    assert_eq!(h.state().session.documents().len(), 2);
    assert_eq!(h.state().session.active().map(|doc| doc.doc.id), active);
    assert_eq!(perspective_crop_ui::quad(h.state()), quad);
    Ok(())
}

/// Closes the other document: the quad and its document stay.
fn the_other_document_closes(h: &mut App, tiled: bool) -> Result<(), String> {
    let quad = perspective_crop_ui::quad(h.state());
    let active = h.state().session.active().map(|doc| doc.doc.id);
    click_close(h, "Reference.psd", tiled)?;
    assert!(h.state().discard.is_none());
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(h.state().session.active().map(|doc| doc.doc.id), active);
    assert!(quad.is_some() && perspective_crop_ui::quad(h.state()) == quad);
    Ok(())
}

#[test]
fn a_complete_quad_protects_only_its_dirty_document_from_its_tab_and_a_partial_one_does_not() -> Result<(), String> {
    let mut h = two_documents(false)?;
    close_is_refused_with_a_quad(&mut h, false)?;
    the_other_document_closes(&mut h, false)?;

    // Reset through the tool before testing a partial session, independently of the tab's focus.
    perspective_crop_ui::cancel(h.state_mut());
    h.run_steps(3);
    assert!(perspective_crop_ui::quad(h.state()).is_none());
    let corner = to_screen(h.state(), [40.0, 30.0]);
    click(&mut h, corner);
    assert!(perspective_crop_ui::pending(h.state()), "one corner starts a partial session");
    assert!(perspective_crop_ui::quad(h.state()).is_none());
    click_close(&mut h, "Edited.psd", false)?;
    assert!(h.state().discard.is_some(), "without a quad the existing dirty-document prompt is available");
    assert_eq!(h.state().session.documents().len(), 1);
    Ok(())
}

#[test]
fn a_complete_quad_in_a_tile_leaves_the_other_tile_and_the_file_close_command_available() -> Result<(), String> {
    let mut h = two_documents(true)?;
    close_is_refused_with_a_quad(&mut h, true)?;
    the_other_document_closes(&mut h, true)?;

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({}))?;
    h.run_steps(2);
    // File Close is available: with the quad pending it asks "Crop the image before closing?" first (#18074),
    // and answering Crop goes on to the dirty document's own question.
    assert!(h.state().discard.is_none(), "the crop question comes before the dirty-document question");
    let id = h.state().framework.dialogs.open_dialogs().last().expect("the crop prompt is open").id;
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "choice", json!("proceed")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
    assert!(h.state().discard.is_some(), "File Close still asks before closing the dirty document");
    Ok(())
}
