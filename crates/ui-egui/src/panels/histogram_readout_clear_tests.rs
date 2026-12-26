//! The Histogram panel's level readout (#30367): choosing another Source or running Uncached Refresh (from the
//! button or the panel menu) empties the dragged range, so Level, Count and Percentile go with it; a Channel
//! change keeps it.

use craft::imaging::ui::histogram::LevelRange;
use craft::imaging::ui::scopes::ScopeCommand;
use serde_json::json;

use super::histogram_panel::{self, HistSourceChoice};
use crate::PhotocraftApp;
use craft::ui::runtime::commands::CommandRef;

fn app_with_range() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.ui.histogram.range = Some(LevelRange::new(29.0, 123.0));
    app
}

#[test]
fn choosing_another_source_empties_the_range() {
    let mut app = app_with_range();
    let before = app.ui.histogram.settings.source.clone();
    app.ui.histogram.settings.source = HistSourceChoice::SelectedLayer.key().into();
    histogram_panel::apply_output(&mut app, &before, true, false);
    assert_eq!(app.ui.histogram.range, None);
}

#[test]
fn a_channel_change_keeps_the_range() {
    let mut app = app_with_range();
    let before = app.ui.histogram.settings.source.clone();
    app.ui.histogram.settings.channel = "luminosity".into();
    histogram_panel::apply_output(&mut app, &before, true, false);
    assert_eq!(app.ui.histogram.range, Some(LevelRange::new(29.0, 123.0)));
}

#[test]
fn the_refresh_button_empties_the_range() {
    let mut app = app_with_range();
    let before = app.ui.histogram.settings.source.clone();
    histogram_panel::apply_output(&mut app, &before, false, true);
    assert_eq!(app.ui.histogram.range, None);
    assert!(app.hist_uncached.is_some());
}

#[test]
fn the_panel_menu_refresh_empties_the_range() {
    let mut app = app_with_range();
    let ctx = app.ctx().clone();
    let command = CommandRef::from(ScopeCommand::Refresh);
    assert!(histogram_panel::run_fired(&mut app, &ctx, &command));
    assert_eq!(app.ui.histogram.range, None);
    assert!(app.hist_uncached.is_some());
}
