//! #28410: a Multichannel document's only visible channel is a grayscale picture, dark where the
//! ink is solid; beside the Quick Mask the ink keeps its own colour, under the overlay.

use photocraft_engine::Session;
use serde_json::json;

use super::*;

const LEFT: usize = 0;
const RIGHT: usize = 7;

/// 8 × 4 px, left half red and right half blue, as Multichannel (Cyan, Magenta, Yellow) with only
/// ink `keep` left. Red has no cyan and solid yellow, blue the other way round; the selection is
/// the left half.
fn one_ink(keep: usize) -> Box<PhotocraftApp> {
    let mut app = three_inks();
    for i in (0..3).rev().filter(|i| *i != keep) {
        app.run("channel.delete", json!({"channel": i})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().doc.channels.len(), 1);
    app
}

fn three_inks() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 4})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app
}

/// The channel view's picture, `None` where the plain composite shows.
fn view(app: &PhotocraftApp) -> Option<Vec<Color32>> {
    let st = app.session.active().unwrap();
    Overlay::of(app, 0, &st.doc, None).and_then(|o| o.render(&st.doc, st.doc.bounds(), 1))
}

fn quick_mask(app: &mut PhotocraftApp, on: bool) {
    app.run("select.editInQuickMaskMode", json!({"on": on})).unwrap();
}

fn eye(app: &mut PhotocraftApp, channel: serde_json::Value, visible: bool) {
    app.run("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
}

fn halves(app: &PhotocraftApp) -> (Color32, Color32) {
    let px = view(app).expect("the lone channel is drawn over the composite");
    (px[LEFT], px[RIGHT])
}

#[test]
fn the_only_ink_is_grayscale_and_dark_where_solid() {
    for (keep, want) in [(0, (Color32::WHITE, Color32::BLACK)), (2, (Color32::BLACK, Color32::WHITE))] {
        let mut app = one_ink(keep);
        assert_eq!(halves(&app), want, "ink {keep}");
        app.run("channel.target", json!({"channel": 0})).unwrap();
        assert_eq!(halves(&app), want, "ink {keep} with its row clicked");
    }
}

#[test]
fn hiding_the_only_ink_during_a_transform_does_not_expose_the_printed_composite() {
    let mut app = one_ink(0);
    app.run("channel.target", json!({"channel": 0})).unwrap();
    let before = halves(&app);
    crate::transform_tool::begin(&mut app, &egui::Context::default()).unwrap();
    eye(&mut app, json!(0), false);
    assert_eq!(halves(&app), (Color32::WHITE, Color32::WHITE));
    eye(&mut app, json!(0), true);
    assert_eq!(halves(&app), before);
    eye(&mut app, json!(0), false);
    crate::transform_tool::cancel(&mut app);
    assert_eq!(halves(&app), (Color32::WHITE, Color32::WHITE));
}

#[test]
fn quick_mask_shows_the_ink_in_colour_under_the_overlay() {
    for click_row in [false, true] {
        let mut app = one_ink(0);
        let before = view(&app);
        quick_mask(&mut app, true);
        if click_row {
            app.run("channel.target", json!({"channel": 0})).unwrap();
            eye(&mut app, json!("quickMask"), true);
        }
        let (selected, masked) = halves(&app);
        assert_eq!(selected, Color32::TRANSPARENT, "the composite's own ink colour shows");
        assert!(masked.r() > masked.g() && masked.a() > 0 && masked.a() < 255, "red overlay outside the selection: {masked:?}");
        quick_mask(&mut app, false);
        assert_eq!(view(&app), before, "leaving Quick Mask brings the grayscale view back");
    }
}

#[test]
fn one_eye_off_in_quick_mask_leaves_the_other_channel_in_grayscale() {
    let mut app = one_ink(0);
    let before = view(&app);
    quick_mask(&mut app, true);
    eye(&mut app, json!(0), false);
    assert_eq!(halves(&app), (Color32::WHITE, Color32::BLACK), "the mask: white inside the selection");
    eye(&mut app, json!(0), true);
    eye(&mut app, json!("quickMask"), false);
    assert_eq!(view(&app), before, "the ink alone");
    eye(&mut app, json!("quickMask"), true);
    eye(&mut app, json!(0), false);
    quick_mask(&mut app, false);
    assert_eq!(view(&app), before, "leaving with the ink hidden");
}

#[test]
fn the_filter_pane_shows_the_composite_where_the_canvas_does() {
    let mut app = one_ink(0);
    quick_mask(&mut app, true);
    eye(&mut app, json!("quickMask"), false);
    eye(&mut app, json!(0), false);
    assert!(view(&app).is_none());
    let st = app.session.active().unwrap();
    assert!(preview(&app, st, &st.doc, 1).is_none());
}

/// Left with the mask alone, the two halves of the ink and of the mask look alike for Cyan; Yellow
/// tells them apart.
#[test]
fn the_mask_alone_is_not_the_ink() {
    let mut app = one_ink(2);
    let ink = halves(&app);
    quick_mask(&mut app, true);
    eye(&mut app, json!(0), false);
    assert_eq!(halves(&app), (ink.1, ink.0));
}

/// An opened document's inks have their eyes off while several print, so the last one left, or the
/// only one in the file, has to count as visible.
#[test]
fn an_opened_documents_only_ink_is_grayscale_and_keeps_its_colour_in_quick_mask() {
    let reopen = |app: &PhotocraftApp| {
        let doc = Document::clone(&app.session.active().unwrap().doc);
        let mut opened = PhotocraftApp::new(Session::new(), crate::Services::default());
        opened.session.open_document(doc, None);
        opened
    };
    let mut deleted = reopen(&three_inks());
    assert!(view(&deleted).is_none(), "several inks keep the composite's colour print");
    for _ in 0..2 {
        deleted.run("channel.delete", json!({"channel": 1})).unwrap();
    }
    for mut app in [reopen(&one_ink(0)), deleted] {
        assert_eq!(halves(&app), (Color32::WHITE, Color32::BLACK));
        quick_mask(&mut app, true);
        assert_eq!(halves(&app).0, Color32::TRANSPARENT, "the ink's colour shows, not the mask alone");
    }
}

/// Deleting down to one ink inside Quick Mask, and redoing that, keeps the ink's colour under the
/// overlay, although an opened document's inks start with their eyes off.
#[test]
fn deleting_down_to_one_ink_in_quick_mask_keeps_its_colour() {
    let doc = Document::clone(&three_inks().session.active().unwrap().doc);
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.session.open_document(doc, None);
    quick_mask(&mut app, true);
    for _ in 0..2 {
        app.run("channel.delete", json!({"channel": 1})).unwrap();
    }
    assert_eq!(halves(&app).0, Color32::TRANSPARENT, "the ink's colour shows, not the mask alone");
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(halves(&app).0, Color32::TRANSPARENT, "after redo");
}

/// Redoing a delete that left one ink keeps the eye the user chose for that ink after the undo,
/// when the delete itself did not switch it on.
#[test]
fn redoing_the_delete_keeps_an_eye_chosen_after_the_undo() {
    let doc = Document::clone(&three_inks().session.active().unwrap().doc);
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.session.open_document(doc, None);
    quick_mask(&mut app, true);
    eye(&mut app, json!(0), true);
    for _ in 0..2 {
        app.run("channel.delete", json!({"channel": 1})).unwrap();
    }
    app.run("edit.undo", json!({})).unwrap();
    eye(&mut app, json!(0), false);
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(halves(&app).0, Color32::WHITE, "the hidden ink stays hidden: the mask alone");
}

/// An eye that is off after the undo for another reason than the user hiding the ink (a click on
/// another ink's row leaves only that eye on) does not stay off through the redo.
#[test]
fn redoing_the_delete_switches_the_ink_on_after_a_row_click() {
    let mut app = three_inks();
    quick_mask(&mut app, true);
    for _ in 0..2 {
        app.run("channel.delete", json!({"channel": 1})).unwrap();
    }
    app.run("edit.undo", json!({})).unwrap();
    app.run("channel.target", json!({"channel": 1})).unwrap();
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(halves(&app).0, Color32::TRANSPARENT, "the ink's colour shows, not the mask alone");
}

/// Two undos and two redos with nothing in between give the view the deletes made.
#[test]
fn redoing_both_deletes_switches_the_ink_on() {
    let doc = Document::clone(&three_inks().session.active().unwrap().doc);
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.session.open_document(doc, None);
    quick_mask(&mut app, true);
    app.run("channel.delete", json!({"channel": 1})).unwrap();
    eye(&mut app, json!(0), true);
    app.run("channel.delete", json!({"channel": 1})).unwrap();
    for _ in 0..2 {
        app.run("edit.undo", json!({})).unwrap();
    }
    for _ in 0..2 {
        app.run("edit.redo", json!({})).unwrap();
    }
    assert_eq!(halves(&app).0, Color32::TRANSPARENT, "the ink's colour shows, not the mask alone");
}

/// Two inks print in colour, one is gray, and undoing the deletes brings the colour print back.
#[test]
fn several_inks_keep_the_colour_print() {
    let mut app = three_inks();
    let before = view(&app);
    app.run("channel.delete", json!({"channel": 2})).unwrap();
    let two = halves(&app);
    assert!(two.0.r() != two.0.g() || two.1.r() != two.1.g(), "two inks still print in colour: {two:?}");
    app.run("channel.delete", json!({"channel": 1})).unwrap();
    let one = halves(&app);
    assert!(one.0.r() == one.0.g() && one.1.r() == one.1.g(), "one ink is neutral: {one:?}");
    app.run("edit.undo", json!({})).unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(view(&app), before);
}
