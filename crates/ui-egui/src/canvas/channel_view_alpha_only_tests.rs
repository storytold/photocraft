//! #28416: a Multichannel document that holds only an alpha channel shows it as a colour overlay on
//! white in Quick Mask, and as a grayscale picture outside it.

use photocraft_engine::Session;
use serde_json::json;

use super::*;

const SELECTED: usize = 0;
const MASKED: usize = 7;

/// 8 × 4 px Multichannel with the left half selected and an empty (black) alpha channel; the
/// first `inks` of Cyan, Magenta and Yellow stay.
fn document(inks: usize) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 4})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    app.run("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    for i in (inks..3).rev() {
        app.run("channel.delete", json!({"channel": i})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().doc.channels.len(), inks + 1);
    app
}

/// `app`'s document as a file opens: every eye at its default, no channel clicked.
fn reopened(app: &PhotocraftApp) -> Box<PhotocraftApp> {
    let doc = Document::clone(&app.session.active().unwrap().doc);
    let mut opened = PhotocraftApp::new(Session::new(), crate::Services::default());
    opened.session.open_document(doc, None);
    opened
}

fn quick_mask(app: &mut PhotocraftApp, on: bool) {
    app.run("select.editInQuickMaskMode", json!({"on": on})).unwrap();
}

fn eye(app: &mut PhotocraftApp, channel: serde_json::Value, visible: bool) {
    app.run("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
}

/// The channel view's picture, `None` where the plain composite shows.
fn view(app: &PhotocraftApp) -> Option<Vec<Color32>> {
    let st = app.session.active().unwrap();
    Overlay::of(app, 0, &st.doc, None).and_then(|o| o.render(&st.doc, st.doc.bounds(), 1))
}

fn halves(app: &PhotocraftApp) -> (Color32, Color32) {
    let px = view(app).expect("the alpha channel is drawn over the composite");
    (px[SELECTED], px[MASKED])
}

fn assert_overlays(app: &PhotocraftApp) {
    let (selected, masked) = halves(app);
    assert!(selected.is_opaque() && masked.is_opaque(), "the black ink below is covered: {selected:?} {masked:?}");
    assert_eq!(selected.r(), 255, "red on white: {selected:?}");
    assert!(selected.g() > 0 && selected.g() < 255 && selected.g() == selected.b(), "{selected:?}");
    assert_eq!(masked.r(), 255, "{masked:?}");
    assert!(masked.g() < selected.g() && masked.g() == masked.b(), "a stronger red outside the selection: {masked:?} {selected:?}");
}

#[test]
fn quick_mask_shows_the_only_alpha_as_its_overlay_on_white() {
    let made = document(0);
    let opened = {
        let mut app = reopened(&made);
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        app
    };
    for mut app in [made, opened] {
        quick_mask(&mut app, true);
        assert_overlays(&app);
    }
}

#[test]
fn the_only_alpha_is_grayscale_outside_quick_mask() {
    let mut app = document(0);
    // The eye switched on with the colour channels showing, too.
    let mut eye_only = reopened(&app);
    eye(&mut eye_only, json!(0), true);
    assert_eq!(halves(&eye_only), (Color32::BLACK, Color32::BLACK));
    let before = view(&app);
    assert_eq!(halves(&app), (Color32::BLACK, Color32::BLACK));
    quick_mask(&mut app, true);
    eye(&mut app, json!("quickMask"), false);
    assert_eq!(view(&app), before, "the alpha alone, still in Quick Mask");
    eye(&mut app, json!("quickMask"), true);
    quick_mask(&mut app, false);
    assert_eq!(view(&app), before, "leaving Quick Mask brings the picture back");
}

#[test]
fn hiding_the_only_alpha_in_quick_mask_leaves_the_mask_in_grayscale() {
    let mut app = document(0);
    quick_mask(&mut app, true);
    eye(&mut app, json!(0), false);
    assert_eq!(halves(&app), (Color32::WHITE, Color32::BLACK));
}

/// An opened document's alpha eye starts off with the colour channels showing: clicking it on and
/// off again must take the overlay away, as it was never the document's own state.
#[test]
fn switching_the_only_alpha_eye_off_in_a_reopened_document_brings_back_the_mask_tint() {
    let mut app = reopened(&document(0));
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    quick_mask(&mut app, true);
    assert_overlays(&app);
    eye(&mut app, json!(0), true);
    assert_overlays(&app);
    eye(&mut app, json!(0), false);
    let (selected, masked) = halves(&app);
    assert!(!selected.is_opaque() && !masked.is_opaque(), "the Quick Mask's tint over the composite: {selected:?} {masked:?}");
}

/// A clicked eye is its own channel's: deleting that channel leaves the other's overlay, and the
/// click follows its channel when the channels before it go or move.
#[test]
fn an_eye_click_stays_with_its_channel() {
    let select = json!({"x": 0, "y": 0, "width": 4, "height": 4});
    // The ink's eye, then the ink is deleted.
    let mut app = reopened(&document(1));
    eye(&mut app, json!(0), false);
    app.run("channel.delete", json!({"channel": 0})).unwrap();
    app.run("select.rect", select.clone()).unwrap();
    quick_mask(&mut app, true);
    assert_overlays(&app);

    // Another alpha channel's eye, then that channel is deleted; and the clicked channel moving up.
    let mut two = document(0);
    two.run("channel.new", json!({"name": "Alpha 2", "fill": "black"})).unwrap();
    for (clicked, keeps_overlay) in [(0, true), (1, false)] {
        let mut app = reopened(&two);
        eye(&mut app, json!(clicked), true);
        eye(&mut app, json!(clicked), false);
        app.run("channel.delete", json!({"channel": 0})).unwrap();
        app.run("select.rect", select.clone()).unwrap();
        quick_mask(&mut app, true);
        let (selected, _) = halves(&app);
        assert_eq!(selected.is_opaque(), keeps_overlay, "clicked channel {clicked}: {selected:?}");
    }

    let mut app = reopened(&two);
    eye(&mut app, json!(0), false);
    app.run("channel.move", json!({"channel": 0, "to": 1})).unwrap();
    let view = &app.session.active().unwrap().channel_view;
    assert_eq!((view.alpha_eye_was_set(0), view.alpha_eye_was_set(1)), (false, true));

    // Image › Mode moves the alpha channel behind the new inks and back.
    let mut app = reopened(&document(0));
    eye(&mut app, json!(0), false);
    app.run("image.mode.grayscale", json!({})).unwrap();
    assert!(app.session.active().unwrap().channel_view.alpha_eye_was_set(0));
    app.run("image.mode.multichannel", json!({})).unwrap();
    let view = &app.session.active().unwrap().channel_view;
    assert_eq!((view.alpha_eye_was_set(0), view.alpha_eye_was_set(1)), (false, true));
}

/// Clicking the alpha channel's row in Quick Mask edits that channel, so its gray values show.
#[test]
fn editing_the_only_alpha_in_quick_mask_shows_its_grays_under_the_mask() {
    let mut app = document(0);
    quick_mask(&mut app, true);
    app.run("channel.target", json!({"channel": 0})).unwrap();
    let (selected, masked) = halves(&app);
    assert_eq!(selected, Color32::BLACK);
    assert!(masked.is_opaque() && masked.r() > 0 && masked.g() == 0, "the Quick Mask's red over black: {masked:?}");
}

/// Documents with inks keep their view: the composite prints below, with the Quick Mask's tint
/// alone or the alpha channel's over it.
#[test]
fn a_document_with_an_ink_keeps_its_view() {
    let mut app = reopened(&document(1));
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    quick_mask(&mut app, true);
    let (selected, masked) = halves(&app);
    assert_eq!(selected, Color32::TRANSPARENT, "the composite shows inside the selection");
    assert!(masked.a() > 0 && !masked.is_opaque(), "the tint alone outside it: {masked:?}");
    eye(&mut app, json!("Alpha 1"), true);
    let (selected, masked) = halves(&app);
    assert!(!selected.is_opaque() && !masked.is_opaque(), "tints over the composite: {selected:?} {masked:?}");
}
