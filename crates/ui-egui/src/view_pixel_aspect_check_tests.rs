//! View › Pixel Aspect Ratio checks the first entry that shows the factor in use (#32409).

use serde_json::{Value, json};

use crate::PhotocraftApp;

const PAR: &str = "view.pixelAspectRatio.";

fn invoke(app: &mut PhotocraftApp, item: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, &format!("{PAR}{item}"), params).unwrap_or_else(|e| panic!("{item}: {e}"));
}

/// The submenu's checked entries, without [`PAR`].
fn checked(app: &PhotocraftApp) -> Vec<String> {
    let rows = crate::menus::menu_rows(app).into_iter();
    rows.filter(|r| r.kind.checked() == Some(true)).filter_map(|r| r.command.id.strip_prefix(PAR).map(str::to_owned)).collect()
}

#[test]
fn the_check_goes_to_the_first_entry_that_shows_the_factor() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();

    invoke(&mut app, "custom", json!({"name": "Untitled", "ratio": 0.91}));
    assert_eq!(checked(&app), ["d1DvNtsc"]);
    assert_eq!(app.ui.view.display_aspect(), 0.91, "the view keeps the factor that was set");

    // No label shows 1.235, so the entry with that factor has the check.
    invoke(&mut app, "custom", json!({"name": "Scope", "ratio": 1.235}));
    assert_eq!(checked(&app), ["saved.Scope"]);

    for (id, _) in crate::view_cmds::FACTORY_PIXEL_ASPECTS {
        invoke(&mut app, id, json!({}));
        assert_eq!(checked(&app), [id]);
    }

    // A factor in use that is no longer saved does not leave a second check on Custom….
    app.ui.view.pixel_aspect = "custom:0.91:Gone".into();
    assert_eq!(checked(&app), ["d1DvNtsc"]);
}
