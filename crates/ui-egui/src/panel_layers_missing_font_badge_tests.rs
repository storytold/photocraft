//! #18326, #20410: a type layer whose font is not installed carries the warning badge on its T thumbnail in the Layers
//! panel, not a warning at the row's end; other layers carry none. Replacing the font clears it and undo brings it
//! back. The row's description keeps its kind word and says the font is missing, so the badge is not told by colour
//! alone. How the badge paints is craft-layers' `panel_badges` test.

use craft::layers::ui::tree::{LayerTree, ThumbBadge};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{H, harness};
use crate::panels::layers_tree::PhotoLayers;

const MISSING: &str = "NoSuchFamily18326";

fn type_layer(app: &mut PhotocraftApp, font: Option<&str>) -> LayerId {
    let mut p = json!({"text": "Hi", "x": 2, "y": 12, "size": 10});
    if let Some(font) = font {
        p["font"] = json!(font);
    }
    app.run("type.create", p).unwrap();
    app.session.active().unwrap().active_layer().unwrap()
}

/// The (thumbnail badge, row-end warning) the Layers panel shows on `id`'s row now.
fn marks(app: &PhotocraftApp, id: LayerId) -> (Option<ThumbBadge>, Option<String>) {
    let info = PhotoLayers::new(app, app.session.active().unwrap(), &Default::default(), false, None).info(&id);
    (info.thumb_badge, info.warning)
}

#[test]
fn only_a_type_layer_with_a_missing_font_has_the_warning_badge_until_the_font_is_replaced() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    let pixels = app.session.active().unwrap().active_layer().unwrap();
    let installed = type_layer(&mut app, None);
    let missing = type_layer(&mut app, Some(MISSING));

    assert_eq!(marks(&app, missing), (Some(ThumbBadge::MissingFont), None), "the type layer with a missing font has the badge, not a row-end warning");
    assert_eq!(marks(&app, installed), (None, None), "a type layer with an installed font has neither");
    assert_eq!(marks(&app, pixels), (None, None), "a pixel layer has neither");

    app.run("type.replaceAllMissingFonts", json!({})).unwrap();
    assert_eq!(marks(&app, missing), (None, None), "the badge goes once the font is replaced");

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(marks(&app, missing), (Some(ThumbBadge::MissingFont), None), "undo brings the missing font and its badge back");
}

/// With No Thumbnails the badge has no thumbnail to sit on: the row-end warning stays the visible sign of the missing
/// font there, and still only on that row.
#[test]
fn with_no_thumbnails_the_missing_font_keeps_its_row_end_warning() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    let installed = type_layer(&mut app, None);
    let missing = type_layer(&mut app, Some(MISSING));
    app.ui.layers_settings.options.thumbnail_size = craft::ui::list::ThumbSize::None;

    assert!(marks(&app, missing).1.is_some(), "the row of the layer with a missing font warns at its end");
    assert_eq!(marks(&app, installed).1, None, "a type layer with an installed font does not");
}

/// A type layer named "Gone" in a font that is not installed over one named "Here" in the default font.
fn two_type_layers() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("type.create", json!({"text": "Here", "name": "Here", "x": 2, "y": 14, "size": 10})).unwrap();
    s.execute("type.create", json!({"text": "Gone", "name": "Gone", "x": 2, "y": 34, "size": 10, "font": MISSING})).unwrap();
    s
}

fn description(h: &H, row: &str) -> String {
    h.get_by_role_and_label(Role::TreeItem, row).accesskit_node().description().unwrap_or_default().to_owned()
}

/// The badge has no access node of its own: in the real panel, the row of the layer with the missing font still names
/// its kind and adds that the font is missing, once: no row-end warning repeats it. The row whose font is installed
/// says nothing of the kind.
#[test]
fn the_row_with_a_missing_font_says_so_and_keeps_its_kind_word() {
    let h = harness(two_type_layers());
    let gone = description(&h, "Gone");
    assert!(gone.contains("type layer") && gone.contains("font missing"), "{gone:?}");
    assert!(!gone.contains("not installed"), "no row-end warning repeats the missing font: {gone:?}");
    let here = description(&h, "Here");
    assert!(here.contains("type layer") && !here.contains("missing"), "{here:?}");
}
