//! #30821: while a filter dialog with the on-canvas preview locator is open, the toolbar and the options bar show the
//! Hand tool; the selected tool itself does not change.

use serde_json::json;

use super::canvas_input::shown_tool;
use crate::PhotocraftApp;
use crate::state::Tool;

const LOCATOR_DIALOGS: [&str; 8] = [
    "filter.noise.median",
    "filter.noise.dustAndScratches",
    "filter.noise.addNoise",
    "filter.noise.reduceNoise",
    "filter.other.maximum",
    "filter.other.minimum",
    "filter.blur.shapeBlur",
    "filter.blur.surfaceBlur",
];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Move);
    app
}

fn cancel(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.cancel::<craft::ui::patterns::form_dialogs::HostedParamDialog>(&ctx));
}

#[test]
fn the_eight_filter_dialogs_show_the_hand_tool_and_leave_the_selected_tool_alone() {
    let mut app = app();
    assert_eq!(shown_tool(&app), Tool::Move);
    for command in LOCATOR_DIALOGS {
        crate::filter_dialog::open(&mut app, command).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert_eq!(shown_tool(&app), Tool::Hand, "{command}");
        assert_eq!(app.ui.tool, Tool::Move, "{command}: the selected tool stays");
        cancel(&mut app);
        assert_eq!(shown_tool(&app), Tool::Move, "{command}: the earlier tool shows again");
    }
}

/// Pins unchanged behaviour: Replace Color keeps the Eyedropper, and Fill too.
#[test]
fn replace_color_and_fill_keep_the_eyedropper() {
    let mut app = app();
    crate::filter_dialog::open(&mut app, crate::filter_dialog::REPLACE_COLOR).unwrap();
    assert_eq!(shown_tool(&app), Tool::Eyedropper);
    cancel(&mut app);
    crate::fill_ui::open_on(&mut app, "foreground");
    assert_eq!(shown_tool(&app), Tool::Eyedropper);
}
