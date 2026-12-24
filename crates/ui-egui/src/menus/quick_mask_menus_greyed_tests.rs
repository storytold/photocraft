//! #31697: in Quick Mask the Image, Edit and Layer entries that cannot work on a mask are greyed and their
//! shortcuts do nothing; the entries that work on the mask stay live.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};

/// Live over a pixel layer outside Quick Mask, greyed in it.
const GREYED: [&str; 26] = [
    "image.mode.grayscale",
    "image.mode.cmyk",
    "image.mode.lab",
    "image.mode.bits16",
    "image.autoColor",
    "image.applyImage",
    "image.calculations",
    "image.adjustments.exposure",
    "image.adjustments.vibrance",
    "image.adjustments.hueSaturation",
    "image.adjustments.colorBalance",
    "image.adjustments.blackWhite",
    "image.adjustments.photoFilter",
    "image.adjustments.channelMixer",
    "image.adjustments.colorLookup",
    "image.adjustments.gradientMap",
    "image.adjustments.selectiveColor",
    "image.adjustments.desaturate",
    "image.adjustments.matchColor",
    "edit.copyMerged",
    "edit.stroke",
    "edit.contentAwareScale",
    "edit.puppetWarp",
    "edit.perspectiveWarp",
    "layer.createClippingMask",
    "layer.mergeLayers",
];

/// Live in Quick Mask as well.
const LIVE: [&str; 14] = [
    "image.adjustments.brightnessContrast",
    "image.adjustments.levels",
    "image.adjustments.curves",
    "image.adjustments.invert",
    "image.adjustments.posterize",
    "image.adjustments.threshold",
    "image.adjustments.shadowsHighlights",
    "image.adjustments.hdrToning",
    "image.adjustments.replaceColor",
    "image.adjustments.equalize",
    "image.autoTone",
    "image.autoContrast",
    "layer.mergeVisible",
    "layer.flattenImage",
];

/// A white Background, a pixel layer with a red dab (active) and a selection.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 30, "height": 30})).unwrap();
    app
}

fn quick_mask(app: &mut PhotocraftApp, on: bool) {
    app.run("select.editInQuickMaskMode", json!({"on": on})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.quick_mask.is_some(), on);
}

/// The ids in `ids` whose menu row, as the menu builds it, is not `enabled`.
fn not(app: &PhotocraftApp, ids: &[&'static str], enabled: bool) -> Vec<&'static str> {
    let rows = crate::menus::menu_rows(app);
    let state = |id: &str| crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled;
    ids.iter().copied().filter(|id| state(id) != enabled).collect()
}

#[test]
fn quick_mask_greys_only_what_cannot_work_on_a_mask() {
    let mut app = app();
    let none: [&str; 0] = [];
    assert_eq!(not(&app, &GREYED, true), none, "live outside Quick Mask");
    assert_eq!(not(&app, &LIVE, true), none, "live outside Quick Mask");

    quick_mask(&mut app, true);
    assert_eq!(not(&app, &GREYED, false), none, "greyed in Quick Mask");
    assert_eq!(not(&app, &LIVE, true), none, "live in Quick Mask");
    let rows = crate::menus::menu_rows(&app);
    let submenus = rows.iter().filter(|r| ["image.mode.", "layer.matting."].iter().any(|p| r.command.id.starts_with(p)));
    assert!(submenus.map(|r| r.enabled).all(|on| !on), "all of Mode and Matting is greyed");

    quick_mask(&mut app, false);
    assert_eq!(not(&app, &GREYED, true), none, "live again after leaving");

    quick_mask(&mut app, true);
    app.run("edit.undo", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.quick_mask.is_none(), "undo takes back Enter Quick Mask");
    assert_eq!(not(&app, &GREYED, true), none, "live again after undoing Enter Quick Mask");
}

#[test]
fn their_shortcuts_change_nothing_in_quick_mask() {
    let mut app = app();
    quick_mask(&mut app, true);
    let mut h = app_harness(app);
    let state = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        (st.history.entries().to_vec(), st.doc.layers.len(), app.framework.dialogs.open_dialogs().len())
    };
    let before = state(h.state());
    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    for (key, modifiers) in [(Key::U, Modifiers::COMMAND), (Key::B, Modifiers::COMMAND), (Key::U, shift), (Key::B, shift), (Key::E, Modifiers::COMMAND)] {
        tap(&mut h, key, modifiers);
        assert_eq!(state(h.state()), before, "{modifiers:?} {key:?}");
    }
    // The same keys work once Quick Mask is left.
    quick_mask(h.state_mut(), false);
    h.run_steps(2);
    tap(&mut h, Key::E, Modifiers::COMMAND);
    assert!(state(h.state()).1 < before.1, "Ctrl+E merges down outside Quick Mask");
}

/// The Properties panel's Mode list has no greyed entries, so the command refuses by itself, before it asks
/// whether to discard the colour.
#[test]
fn a_mode_change_is_refused_in_quick_mask_without_a_question() {
    let mut app = app();
    let ctx = app.ctx().clone();
    quick_mask(&mut app, true);
    for id in ["image.mode.grayscale", "image.mode.bits32", "image.mode.cmyk"] {
        let refused = crate::menus::invoke(&mut app, &ctx, id, json!({}));
        assert!(refused.as_ref().is_err_and(|why| why.contains("Quick Mask")), "{id}: {refused:?}");
        assert!(app.framework.dialogs.open_dialogs().is_empty(), "{id} asks nothing");
    }
}
