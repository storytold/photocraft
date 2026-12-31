//! View menu with no document open (#19551): the items the reference application greys are greyed, they change
//! nothing when run anyway, and the rest of the menu keeps its state.

use serde_json::json;

use crate::PhotocraftApp;

/// Greyed with no document open.
const NEEDS_DOCUMENT: [&str; 8] = [
    "view.rulers",
    "view.snap",
    "view.flipHorizontal",
    "view.patternPreview",
    "view.extras",
    "view.pixelAspectRatioCorrection",
    "view.pixelAspectRatio.square",
    "view.pixelAspectRatio.custom",
];

/// Reachable with no document open, as today. Show › Grid is not: without a document only Show Extras Options… is
/// enabled in View › Show (#18528, measured, later than this test).
const KEPT: [&str; 1] = ["view.lockGuides"];

fn app_without_document() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let rows = crate::menus::menu_rows(app);
    crate::menus::row(&rows, id).and_then(|row| row.kind.checked())
}

#[test]
fn view_items_that_need_a_document_are_greyed_until_one_opens() {
    let mut app = app_without_document();
    for id in NEEDS_DOCUMENT {
        assert!(!enabled(&app, id), "{id} is greyed with no document");
    }
    assert!(!enabled(&app, "view.snapTo.guides"), "Snap To needs an open document (#19605)");
    let kept: Vec<bool> = KEPT.iter().map(|id| enabled(&app, id)).collect();
    let extras_without_document = checked(&app, "view.extras");
    assert_eq!(checked(&app, "view.snap"), Some(true), "Snap is greyed with its check mark (#32394)");
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    for id in NEEDS_DOCUMENT {
        // A new document has square pixels, which leave nothing to correct (#27926).
        assert_eq!(enabled(&app, id), id != "view.pixelAspectRatioCorrection", "{id} with a document");
    }
    assert!(enabled(&app, "view.snapTo.guides"), "Snap To Guides is live with a document and Extras");
    // The other items keep their state and Extras keeps its check mark.
    assert_eq!(KEPT.iter().map(|id| enabled(&app, id)).collect::<Vec<_>>(), kept);
    assert_eq!(checked(&app, "view.extras"), extras_without_document);
}

#[test]
fn running_them_with_no_document_changes_nothing_and_the_next_document_opens_plain() {
    let mut app = app_without_document();
    let ctx = app.ctx().clone();
    let before = (
        checked(&app, "view.flipHorizontal"),
        app.ui.view.pattern_preview,
        app.ui.view.extras,
        app.ui.view.pixel_aspect.clone(),
        app.ui.extras.rulers,
        app.active_snap(),
    );
    for id in NEEDS_DOCUMENT {
        let error = crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap_err();
        assert!(error.to_lowercase().contains("no document"), "{id}: {error}");
    }
    let after = (
        checked(&app, "view.flipHorizontal"),
        app.ui.view.pattern_preview,
        app.ui.view.extras,
        app.ui.view.pixel_aspect.clone(),
        app.ui.extras.rulers,
        app.active_snap(),
    );
    assert_eq!(after, before);
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    assert!(checked(&app, "view.flipHorizontal") == Some(false) && !app.ui.view.pattern_preview);
    assert_eq!(checked(&app, "view.snap"), Some(true), "the refused runs did not turn Snap off for the new document");
}
