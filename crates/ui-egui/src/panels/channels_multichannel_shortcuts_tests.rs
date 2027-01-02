use egui::{Key, Modifiers};
use serde_json::json;

use super::{Row, rows, shortcut_labels};
use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};

fn targeted_row(app: &PhotocraftApp) -> Option<Row> {
    rows(app).into_iter().find(|row| row.targeted).map(|row| row.key)
}

#[test]
fn numbered_keys_select_the_channels_panel_rows() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": "rgb"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("channel.new", json!({"name": "Saved alpha"})).unwrap();
    let mut harness = app_harness(app);

    tap(&mut harness, Key::Num3, Modifiers::COMMAND);
    assert_eq!(targeted_row(harness.state()), Some(Row::Alpha(0)));
    tap(&mut harness, Key::Num6, Modifiers::COMMAND);
    assert_eq!(targeted_row(harness.state()), Some(Row::Alpha(3)));
    tap(&mut harness, Key::Num2, Modifiers::COMMAND);
    let channel_rows = rows(harness.state());
    assert_eq!(
        channel_rows.iter().filter(|row| row.targeted).map(|row| row.key).collect::<Vec<_>>(),
        [Row::Alpha(0), Row::Alpha(1), Row::Alpha(2)],
        "Cmd+2 targets all inks and leaves the saved alpha untargeted",
    );

    harness.state_mut().run(crate::panels::QUICK_MASK, json!({})).unwrap();
    tap(&mut harness, Key::Num3, Modifiers::COMMAND);
    assert_eq!(targeted_row(harness.state()), Some(Row::Alpha(0)));
    let labels = shortcut_labels(harness.state(), &rows(harness.state())).unwrap();
    assert!(labels.last().unwrap().as_ref().unwrap().ends_with('7'));
    tap(&mut harness, Key::Num7, Modifiers::COMMAND);
    assert_eq!(targeted_row(harness.state()), Some(Row::QuickMask));
}

#[test]
fn multichannel_labels_follow_the_inks_and_stop_at_nine() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 20, "height": 10, "mode": "cmyk"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    let digits =
        |app: &PhotocraftApp| shortcut_labels(app, &rows(app)).unwrap().into_iter().map(|label| label.and_then(|s| s.chars().last())).collect::<Vec<_>>();
    assert_eq!(digits(&app), [Some('3'), Some('4'), Some('5'), Some('6')]);
    for _ in 0..3 {
        app.run("channel.new", json!({})).unwrap();
    }
    app.run(crate::panels::QUICK_MASK, json!({})).unwrap();
    assert_eq!(&digits(&app)[4..], &[Some('7'), Some('8'), Some('9'), None]);
}

/// #28411: one channel is numbered like several, and the keys pick the rows that show them.
#[test]
fn a_single_channel_and_the_quick_mask_answer_to_the_keys_they_show() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 20, "height": 10, "mode": "grayscale"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run(crate::panels::QUICK_MASK, json!({})).unwrap();
    let labels = shortcut_labels(&app, &rows(&app)).unwrap();
    let digits: Vec<_> = labels.into_iter().map(|label| label.and_then(|s| s.chars().last())).collect();
    assert_eq!(digits, [Some('3'), Some('4')]);

    let mut harness = app_harness(app);
    for (key, row) in [(Key::Num3, Row::Alpha(0)), (Key::Num4, Row::QuickMask), (Key::Num2, Row::Alpha(0))] {
        tap(&mut harness, key, Modifiers::COMMAND);
        assert_eq!(targeted_row(harness.state()), Some(row), "{key:?}");
    }
}

use egui::PointerButton;
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};

type H = Harness<'static, Box<PhotocraftApp>>;

fn click_row(h: &mut H, name: &str) {
    let panel = crate::panel_docking::probe::group_rect(h, "channels").expect("the Channels panel is drawn");
    let at = h
        .query_all(by().label(name))
        .map(|node| node.rect())
        .find(|rect| panel.contains(rect.center()))
        .unwrap_or_else(|| panic!("the Channels panel lists {name}"))
        .center();
    let before = h.ctx.memory(|m| m.focused());
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    let focused = h.ctx.memory(|m| m.focused());
    assert!(focused.is_some() && focused != before, "the click on {name} gives the list the focus");
}

fn channel_names(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().doc.channels.iter().map(|channel| channel.name.clone()).collect()
}

/// Delete with several inks active removes exactly those inks and keeps the untargeted Saved alpha.
#[test]
fn delete_with_three_active_inks_keeps_the_untargeted_saved_alpha() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": "rgb"})).unwrap();
    app.run("channel.new", json!({"name": "Saved"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("window.panel.channels", json!({"show": true})).unwrap();
    let mut h = app_harness(app);
    click_row(&mut h, "Cyan");
    tap(&mut h, Key::Num2, Modifiers::COMMAND);
    assert_eq!(
        rows(h.state()).iter().filter(|row| row.targeted).map(|row| row.key).collect::<Vec<_>>(),
        [Row::Alpha(0), Row::Alpha(1), Row::Alpha(2)],
        "all three inks are active and Saved is not",
    );
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(channel_names(&h), ["Saved"], "Delete removes the three active inks only");
}

#[test]
fn delete_with_two_active_inks_keeps_the_untargeted_saved_alpha() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": "rgb"})).unwrap();
    app.run("channel.new", json!({"name": "Saved"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app.run("channel.delete", json!({"channel": "Magenta"})).unwrap();
    app.run("window.panel.channels", json!({"show": true})).unwrap();
    let mut h = app_harness(app);
    click_row(&mut h, "Cyan");
    tap(&mut h, Key::Num2, Modifiers::COMMAND);
    assert_eq!(
        rows(h.state()).iter().filter(|row| row.targeted).map(|row| row.key).collect::<Vec<_>>(),
        [Row::Alpha(0), Row::Alpha(1)],
        "both remaining inks are active and Saved is not",
    );
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(channel_names(&h), ["Saved"], "Delete removes the two active inks only");
}

#[test]
fn a_same_pass_duplicate_delete_of_a_removed_original_index_is_a_no_op() {
    // Original channels: Cyan 0, Magenta 1, Yellow 2, Saved 3 (untargeted). After Cyan and Magenta are
    // removed, Yellow is at current index 0 and Saved at 1: a repeat Delete for original 1 must not
    // resolve to Yellow, and a repeat for original 0 must not resolve to Saved.
    assert_eq!(super::remapped_delete(0, &[0, 1]), None);
    assert_eq!(super::remapped_delete(1, &[0, 1]), None);
    // A distinct original still remaps past the successful deletions.
    assert_eq!(super::remapped_delete(2, &[0, 1]), Some(0));
    assert_eq!(super::remapped_delete(3, &[0, 1]), Some(1));
    // A refused deletion is not recorded, so its repeat is tried again rather than skipped.
    assert_eq!(super::remapped_delete(1, &[0]), Some(0));
    assert_eq!(super::remapped_delete(1, &[]), Some(1));
}
