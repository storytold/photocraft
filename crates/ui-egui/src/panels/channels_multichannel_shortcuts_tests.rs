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
