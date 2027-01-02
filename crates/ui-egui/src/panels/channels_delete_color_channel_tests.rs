//! #15675: Delete Channel acts on one colour row of the Channels panel: in the row's menu, in the panel menu, with the
//! trash button and by dropping the row on it. The channel goes, the document becomes Multichannel with the other plates
//! and the saved channels, and one undo brings all of it back. Where the document cannot lose a colour channel, the rows
//! do not offer it. A Free Transform box has to close first.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::Queryable;
use photocraft_doc::ColorMode;
use serde_json::{Value, json};

use super::{Row, rows};
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::layers_panel_nodes::{H, menu_item, right_click, row};
use crate::panels::QUICK_MASK;

const DELETE: &str = "Delete Channel";

/// A 64 x 48 px document of `mode` with the alpha channel "Saved", all its colours active and the Channels panel in
/// front. `steps` run on it last.
fn app(mode: &str, steps: &[(&str, Value)]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "mode": mode})).unwrap();
    app.run("channel.new", json!({"name": "Saved"})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.run("window.panel.channels", json!({"show": true})).unwrap();
    for (command, params) in steps {
        app.run(command, params.clone()).unwrap();
    }
    app
}

/// The colour mode, the saved, spot and ink channels, and the history states.
fn document(app: &PhotocraftApp) -> (ColorMode, Vec<String>, Vec<String>) {
    let st = app.session.active().unwrap();
    (st.doc.mode, st.doc.channels.iter().map(|channel| channel.name.clone()).collect(), st.history.entries().to_vec())
}

/// A press at `from` and a release at `to`, with moves between them.
fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(2);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    for step in 1..=8 {
        h.event(Event::PointerMoved(from.lerp(to, step as f32 / 8.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
}

fn click(h: &mut H, at: Pos2) {
    drag(h, at, at);
    // The dock's popup shows a few passes after the request.
    h.run_steps(12);
}

/// The ways to delete the channel of a row in the panel.
#[derive(Clone, Copy, Debug)]
enum Way {
    RowMenu,
    PanelMenu,
    TrashClick,
    TrashDrop,
}

fn delete(h: &mut H, name: &str, way: Way) {
    let at = row(h, name).center();
    let trash = h.get_by_role_and_label(Role::Button, "Delete current channel").rect().center();
    match way {
        Way::RowMenu => right_click(h, at),
        Way::TrashDrop => return drag(h, at, trash),
        Way::PanelMenu | Way::TrashClick => click(h, at),
    }
    match way {
        Way::TrashClick => return click(h, trash),
        Way::PanelMenu => {
            let button = h.get_by_role_and_label(Role::TabPanel, "Channels").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
            click(h, button);
        }
        Way::RowMenu | Way::TrashDrop => {}
    }
    let item = menu_item(h, DELETE).unwrap_or_else(|| panic!("{way:?} offers {DELETE} for {name}"));
    click(h, item);
}

#[test]
fn every_way_deletes_the_green_channel_in_one_undo_step() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for way in [Way::RowMenu, Way::PanelMenu, Way::TrashClick, Way::TrashDrop] {
        let mut h = app_harness(app("rgb", &[]));
        let before = document(h.state());
        delete(&mut h, "Green", way);
        let mut history = before.2.clone();
        history.push(DELETE.into());
        let expected = (ColorMode::Multichannel, ["Cyan", "Yellow", "Saved"].map(String::from).to_vec(), history);
        assert_eq!(document(h.state()), expected, "{way:?}");
        assert!(crate::dialogs::alerts::alerts(h.state()).is_empty(), "{way:?} asks nothing");

        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(4);
        assert_eq!((document(h.state()).0, document(h.state()).1), (before.0, before.1), "{way:?}, undone");
        row(&h, "Green");
    }
}

#[test]
fn a_cmyk_and_a_lab_document_lose_the_channel_of_the_row() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // Multichannel numbers the channels of a Lab document: "Lightness" is Alpha 1.
    for (mode, name, left) in [("cmyk", "Black", &["Cyan", "Magenta", "Yellow", "Saved"][..]), ("lab", "Lightness", &["Alpha 2", "Alpha 3", "Saved"])] {
        let mut h = app_harness(app(mode, &[]));
        delete(&mut h, name, Way::RowMenu);
        let (now, channels, _) = document(h.state());
        assert_eq!(now, ColorMode::Multichannel, "{mode}");
        assert_eq!(channels, left, "{mode} without {name}");
    }
}

#[test]
fn only_a_document_that_can_lose_a_colour_channel_offers_it() {
    for (what, mode, steps, offers) in [
        ("RGB", "rgb", vec![], 3),
        ("RGB at 16 bits per channel", "rgb", vec![("image.mode.bits16", json!({}))], 3),
        ("CMYK", "cmyk", vec![], 4),
        ("Lab", "lab", vec![], 3),
        ("RGB at 32 bits per channel", "rgb", vec![("image.mode.bits32", json!({}))], 0),
        ("RGB in Quick Mask", "rgb", vec![(QUICK_MASK, json!({}))], 0),
        ("Grayscale", "grayscale", vec![], 0),
    ] {
        let rows = rows(&app(mode, &steps));
        let offered: Vec<Row> = rows.iter().filter(|row| row.allow_color_deletion).map(|row| row.key).collect();
        assert_eq!(offered, (0..offers).map(Row::Color).collect::<Vec<_>>(), "{what}");
    }
}

/// The box stands on a layer, and a Multichannel document has none for it: its pending change would be lost.
#[test]
fn a_pending_transform_keeps_the_channel_and_its_box() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for way in [Way::RowMenu, Way::PanelMenu, Way::TrashClick, Way::TrashDrop] {
        let mut app = app("rgb", &[("layer.new.layer", json!({})), ("edit.fill", json!({"color": "#336699"}))]);
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
        app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(craft::behavior::kurbo::Vec2::new(8.0, 4.0)));
        let mut h = app_harness(app);
        let before = (document(h.state()), serde_json::to_value(&h.state().ui.transform).unwrap());
        delete(&mut h, "Green", way);
        assert_eq!((document(h.state()), serde_json::to_value(&h.state().ui.transform).unwrap()), before, "{way:?} under the box");
        assert_eq!(h.state().ui.status, "Commit or cancel the transform first", "{way:?}");

        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(4);
        delete(&mut h, "Green", way);
        assert_eq!(document(h.state()).0, ColorMode::Multichannel, "{way:?} once the box is closed");
    }
}

/// Only the colours of the box's own document wait for it: a saved channel, and another document, have no part in it.
#[test]
fn a_pending_transform_keeps_no_other_channel() {
    let mut app = app("rgb", &[("layer.new.layer", json!({})), ("edit.fill", json!({"color": "#336699"}))]);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    let refusal = app.run("channel.delete", json!({"channel": {"color": 3}})).unwrap_err();
    assert!(refusal.contains("channel.color"), "RGB has no such channel: {refusal}");
    app.run("channel.delete", json!({"channel": "Saved"})).unwrap();
    assert!(document(&app).1.is_empty());
    assert!(app.ui.transform.is_some(), "the box stays open");

    app.session.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("channel.delete", json!({"channel": {"color": 1}})).unwrap();
    assert_eq!(document(&app).0, ColorMode::Multichannel);
}
