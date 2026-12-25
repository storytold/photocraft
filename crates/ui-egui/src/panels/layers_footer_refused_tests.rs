//! The Layers panel's new-adjustment button menu greys each entry whose command the active document refuses, as the
//! Layer menu does (#26481, #26555, #26584, #26900), and keeps the others live.

use craft::layers::ui::tree::LayerTree;
use serde_json::json;

use crate::PhotocraftApp;

/// An app with one document made by `file.new` with `params`, then `then` (a mode change) if given.
fn app(params: serde_json::Value, then: Option<(&str, serde_json::Value)>) -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", params).unwrap();
    if let Some((command, p)) = then {
        session.execute(command, p).unwrap();
    }
    PhotocraftApp::new(session, crate::Services::default())
}

/// Each footer entry's command and whether the entry is live.
fn footer_entries(app: &PhotocraftApp) -> Vec<(String, bool)> {
    let tree = super::layers_tree::PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None);
    tree.footer().adjustment_menu.iter().filter_map(|e| e.value().map(|id| (id.clone(), e.is_enabled()))).collect()
}

#[test]
fn each_entry_is_live_exactly_when_its_command_can_run() {
    let documents = [
        app(json!({"width": 16, "height": 16}), None),
        app(json!({"width": 16, "height": 16, "mode": "grayscale"}), None),
        app(json!({"width": 16, "height": 16, "depth": 32}), None),
        app(json!({"width": 16, "height": 16, "mode": "cmyk"}), None),
        app(json!({"width": 16, "height": 16}), Some(("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})))),
        app(json!({"width": 16, "height": 16, "mode": "grayscale"}), Some(("image.mode.bitmap", json!({"method": "threshold"})))),
    ];
    let mut greyed = 0;
    for app in &documents {
        let doc = &app.session.active().unwrap().doc;
        let entries = footer_entries(app);
        assert!(entries.len() > 10, "{:?}: the menu lists {} entries", doc.mode, entries.len());
        for (id, live) in entries {
            assert_eq!(live, crate::menus::is_enabled(app, &id), "{:?} {:?}: {id}", doc.mode, doc.depth);
            greyed += usize::from(!live);
        }
    }
    assert!(greyed > 0, "some entry is refused in one of the documents");
}

#[test]
fn colour_balance_vibrance_and_color_lookup_grey_in_grayscale_with_the_reason_and_stay_live_in_rgb() {
    let live = |app: &PhotocraftApp, id: &str| footer_entries(app).into_iter().find(|(e, _)| e == id).map(|(_, on)| on);
    let rgb = app(json!({"width": 16, "height": 16}), None);
    let gray = app(json!({"width": 16, "height": 16, "mode": "grayscale"}), None);
    let tree = super::layers_tree::PhotoLayers::new(&gray, gray.session.active().unwrap(), &Default::default(), false, None);
    let footer = tree.footer();
    for id in ["layer.newAdjustmentLayer.colorBalance", "layer.newAdjustmentLayer.vibrance", "layer.newAdjustmentLayer.colorLookup"] {
        assert_eq!(live(&rgb, id), Some(true), "{id} in RGB");
        assert_eq!(live(&gray, id), Some(false), "{id} in Grayscale");
        // The greyed entry names the command's own refusal, as its tooltip and accessible description.
        let entry = footer.adjustment_menu.iter().find(|e| e.value().is_some_and(|v| v == id)).unwrap();
        let why = gray.session.disabled_reason(id).expect("the command refuses Grayscale");
        assert_eq!(entry.why_disabled().map(|l| l.as_str()), Some(why.as_str()), "{id}");
    }
}
