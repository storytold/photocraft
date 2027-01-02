//! #19854: a Multichannel document's tab names its first active ink, not the mode: "(Cyan/8...)" with every
//! ink targeted (#28473), "(Cyan/8)" with one; Quick Mask keeps "(Quick Mask/8)".

use serde_json::json;

use crate::PhotocraftApp;

use super::tab_title_at;

fn title(app: &PhotocraftApp) -> String {
    tab_title_at(app, 0, 100.0)
}

#[test]
fn the_tab_names_the_first_active_ink_outside_quick_mask() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 10, "name": "oracle", "depth": 16})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Cyan/16...)");

    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Quick Mask/16)");
    app.run("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Cyan/16...)", "leaving Quick Mask names the ink again");

    app.run("channel.target", json!({"channel": 1})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Magenta/16)");

    app.run("channel.new", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(title(&app), "oracle @ 100% (Cyan/16...)", "an alpha channel behind the inks changes nothing");
}
