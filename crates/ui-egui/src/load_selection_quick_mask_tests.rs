//! #30738: while Quick Mask mode is on, Select › Load Selection lists the Quick Mask last and opens on it. OK selects
//! the unmasked area and leaves the mode on. With the mode off the entry is not there.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use serde_json::{Value, json};

use super::channel_form;
use crate::PhotocraftApp;

const LOAD: &str = "select.loadSelection";

fn app(quick_mask: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    // The alpha channel holds another area than the Quick Mask, so OK on the wrong entry shows.
    app.run("select.rect", json!({"x": 30, "y": 30, "width": 10, "height": 10})).unwrap();
    app.run("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    if quick_mask {
        app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    } else {
        app.run("select.deselect", json!({})).unwrap();
    }
    app
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, LOAD, json!({})).unwrap();
    passes(app, 3);
    *app.framework.dialogs.stack().ids().collect::<Vec<_>>().last().expect("an open dialog")
}

fn channel(app: &PhotocraftApp, id: DialogId) -> Value {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(fields).unwrap().get("channel").cloned().unwrap_or(Value::Null)
}

/// The Channel list's `(id, label)` entries, as the dialog builds them.
fn entries(app: &mut PhotocraftApp) -> Vec<(String, String)> {
    let rows = crate::i18n::with_language(crate::i18n::Lang::EN, || channel_form(app, LOAD).expect("Load Selection has a form").0);
    let row = rows.into_iter().find(|p| p.key == "channel").expect("a Channel row");
    let ParamKind::Choice { options, .. } = row.kind else { panic!("Channel is a menu") };
    options.into_iter().map(|(id, label)| (id, label.as_str().to_owned())).collect()
}

#[test]
fn in_quick_mask_mode_the_list_ends_with_the_quick_mask_and_opens_on_it() {
    let mut app = app(true);
    let list = entries(&mut app);
    assert_eq!(list.last().map(|(id, label)| (id.as_str(), label.as_str())), Some(("quickMask", "Quick Mask")), "{list:?}");
    let alpha = list.iter().position(|(id, _)| id == "Alpha 1").expect("the alpha channel");
    assert!(alpha < list.len() - 1, "after the alpha channels: {list:?}");
    let id = open(&mut app);
    assert_eq!(channel(&app, id), json!("quickMask"));
}

#[test]
fn ok_selects_the_unmasked_area_and_leaves_the_mode_on() {
    let mut app = app(true);
    let id = open(&mut app);
    let ctx = app.ctx().clone();
    let steps = app.session.active().unwrap().history.past_len();
    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    passes(&mut app, 3);
    let st = app.session.active().unwrap();
    assert!(st.doc.quick_mask.is_some(), "still in Quick Mask mode");
    assert_eq!(st.history.past_len(), steps + 1);
    assert_eq!(st.doc.selection.as_ref().map(|s| s.content_bounds()), Some(photocraft_geom::Rect::new(0, 0, 20, 20)));
}

#[test]
fn with_the_mode_off_the_entry_is_not_there_and_the_first_channel_is_chosen() {
    let mut app = app(false);
    assert!(entries(&mut app).iter().all(|(id, _)| id != "quickMask"));
    let id = open(&mut app);
    assert_eq!(channel(&app, id), json!("Alpha 1"));
}

/// `app(false)` plus an alpha channel saved under the Quick Mask's id, `quickMask`, and the mode turned on when asked.
fn with_an_alpha_named_quick_mask(quick_mask: bool) -> Box<PhotocraftApp> {
    with_an_alpha_named(quick_mask, "quickMask")
}

/// `app(false)` plus an alpha channel saved as `name`, and the mode turned on when asked.
fn with_an_alpha_named(quick_mask: bool, name: &str) -> Box<PhotocraftApp> {
    let mut app = app(false);
    app.run("select.rect", json!({"x": 40, "y": 0, "width": 10, "height": 10})).unwrap();
    app.run("select.saveSelection", json!({"name": name})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    if quick_mask {
        app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    } else {
        app.run("select.deselect", json!({})).unwrap();
    }
    app
}

/// An alpha channel named `quickMask` does not add a second Quick Mask row: the list ends with one, and opens on it.
#[test]
fn an_alpha_channel_named_like_the_quick_mask_gives_one_row() {
    let mut app = with_an_alpha_named_quick_mask(true);
    let list = entries(&mut app);
    assert_eq!(list.iter().filter(|(id, _)| id == "quickMask").count(), 1, "{list:?}");
    assert_eq!(list.last().map(|(id, label)| (id.as_str(), label.as_str())), Some(("quickMask", "Quick Mask")), "{list:?}");
}

/// The engine reads "Quick Mask" in any case as the Quick Mask too, so an alpha channel saved so does not give a second row.
#[test]
fn an_alpha_channel_named_quick_mask_with_a_space_gives_one_row() {
    for name in ["Quick Mask", "quick mask", "QUICKMASK"] {
        let mut app = with_an_alpha_named(true, name);
        let list = entries(&mut app);
        assert_eq!(list.iter().filter(|(_, label)| label == "Quick Mask").count(), 1, "{name}: {list:?}");
        assert_eq!(list.last().map(|(id, label)| (id.as_str(), label.as_str())), Some(("quickMask", "Quick Mask")), "{name}: {list:?}");
        assert!(list.iter().all(|(id, _)| !id.eq_ignore_ascii_case(name) || id == "quickMask"), "{name}: {list:?}");
    }
}

/// With the mode off, an alpha channel named `quickMask` keeps its own name in Load Selection and Save Selection.
#[test]
fn with_the_mode_off_an_alpha_channel_named_quick_mask_keeps_its_name() {
    let mut app = with_an_alpha_named_quick_mask(false);
    let list = entries(&mut app);
    assert!(list.contains(&("quickMask".to_owned(), "quickMask".to_owned())), "{list:?}");
    let rows = crate::i18n::with_language(crate::i18n::Lang::EN, || channel_form(&app, "select.saveSelection").expect("a form").0);
    let row = rows.into_iter().find(|p| p.key == "channel").expect("a Channel row");
    let ParamKind::Choice { options, .. } = row.kind else { panic!("Channel is a menu") };
    let saved: Vec<(String, String)> = options.into_iter().map(|(id, label)| (id, label.as_str().to_owned())).collect();
    assert!(saved.contains(&("quickMask".to_owned(), "quickMask".to_owned())), "{saved:?}");
}

/// `app(true)`, but with a layer of the given kind added and active before Quick Mask mode is entered.
fn quick_mask_with_layer(masked: bool) -> Box<PhotocraftApp> {
    let mut app = app(false);
    app.run("layer.new.layer", json!({})).unwrap();
    if masked {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    app
}

/// The measured case had no entries of the active layer's own. With a normal or a masked layer active the issue
/// asks to keep today's behaviour: no Quick Mask entry. The list is the layer's entries, then the alpha channels
/// (#30737), and the dialog opens on the first entry.
#[test]
fn with_a_normal_or_masked_layer_active_there_is_no_quick_mask_entry_and_the_layer_leads() {
    for masked in [false, true] {
        let mut app = quick_mask_with_layer(masked);
        assert!(app.session.active().unwrap().doc.quick_mask.is_some(), "in Quick Mask mode");
        let list = entries(&mut app);
        assert!(list.iter().all(|(id, _)| id != "quickMask"), "masked {masked}: {list:?}");
        assert_eq!(list.last().map(|(id, _)| id.as_str()), Some("Alpha 1"), "masked {masked}: {list:?}");
        let id = open(&mut app);
        assert_eq!(channel(&app, id), json!(if masked { "mask" } else { "transparency" }), "masked {masked}");
    }
}
