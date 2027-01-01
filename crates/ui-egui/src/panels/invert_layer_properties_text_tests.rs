use serde_json::json;

use super::{app_harness, label_rect, layer};
use egui_kittest::kittest::{NodeT, Queryable};

/// #25677: a new Invert adjustment keeps its Properties page even when its path has a vector mask.
#[test]
fn a_new_invert_adjustment_shows_its_properties_before_an_explicit_mask_target() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
    h.state_mut().ui.properties_layer = Some(id.0);
    h.state_mut().ui.vector_mask_target = true;
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "new Invert shows its Adjustment page");
}

#[test]
fn invert_properties_header_uses_the_locale_translation() {
    let lang = crate::i18n::fixture_lang("fr", "\tInvert\tInversion\n");
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 96, "height": 64, "mode": "rgb", "depth": 8})).unwrap();
    session.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    let mut app = crate::PhotocraftApp::new(session, Default::default());
    app.ui.properties_layer = Some(id.0);
    let body = crate::panels::registry::entry("properties").unwrap().body;
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(560.0, 700.0)).build_ui_state(
        move |ui, app: &mut Box<crate::PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(lang, || body(app, ui));
        },
        app,
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert!(label_rect(&h, "Inversion").is_some(), "the Invert Properties header is translated");
}

#[test]
fn the_mask_tab_shows_the_vector_editor_for_vector_only_invert() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    if h.state().session.active().unwrap().doc.layer(id).unwrap().mask.is_some() {
        h.state_mut().run("layer.layerMask.delete", json!({"layer": id.0})).unwrap();
    }
    h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
    let layer = h.state().session.active().unwrap().doc.layer(id).unwrap();
    assert!(layer.mask.is_none() && layer.vector_mask.is_some(), "the fixture has only a vector mask");

    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.state_mut().ui.vector_mask_target = false;
    h.run_steps(2);
    h.query_all_by_role(egui::accesskit::Role::Tab).find(|tab| tab.accesskit_node().label().as_deref() == Some("Mask")).unwrap().click();
    h.run_steps(2);
    assert!(h.query_all_by_label("Density").next().is_some(), "Invert vector-only Mask tab shows vector controls");
    assert!(h.query_all_by_label("Feather").next().is_some(), "Invert vector-only Mask tab retains feather control");
}

/// #34495: an Invert layer without any mask shows its note on a page with no tabs, not an empty Mask page.
#[test]
fn an_invert_layer_without_a_mask_shows_its_note_and_no_tabs() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    if h.state().session.active().unwrap().doc.layer(id).unwrap().mask.is_some() {
        h.state_mut().run("layer.layerMask.delete", json!({"layer": id.0})).unwrap();
    }
    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.state_mut().ui.vector_mask_target = false;
    h.run_steps(3);
    let layer = h.state().session.active().unwrap().doc.layer(id).unwrap();
    assert!(layer.mask.is_none() && layer.vector_mask.is_none(), "the fixture has no mask");
    assert_eq!(h.query_all_by_role(egui::accesskit::Role::Tab).count(), 0, "no tabs without a mask");
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "the Adjustment page shows its note");
}

/// The Adjustment or Mask tab of the Invert Properties.
fn invert_tab<'a>(h: &'a egui_kittest::Harness<'_, Box<crate::PhotocraftApp>>, name: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(egui::accesskit::Role::Tab)
        .find(|tab| tab.accesskit_node().label().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the {name} tab of the Invert Properties"))
}

/// The bounds of the title's painted text in the header's title `row`: the row's node spans the whole row, so only
/// the painted glyphs say where the title ends.
fn painted_title(h: &egui_kittest::Harness<'_, Box<crate::PhotocraftApp>>, title: &str, row: egui::Rect) -> Option<egui::Rect> {
    fn walk(shape: &egui::Shape, title: &str, row: egui::Rect, out: &mut Option<egui::Rect>) {
        match shape {
            egui::Shape::Text(text) => {
                // The title may be cut with an ellipsis on a narrow row.
                let shown = text.galley.text().trim_end_matches('…');
                let bounds = text.visual_bounding_rect();
                if !shown.is_empty() && title.starts_with(shown) && row.contains(bounds.center()) {
                    *out = Some(out.map_or(bounds, |seen| seen.union(bounds)));
                }
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, title, row, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| walk(&clipped.shape, title, row, out)),
            _ => {}
        }
    }
    let mut out = None;
    h.output().shapes.iter().for_each(|clipped| walk(&clipped.shape, title, row, &mut out));
    out
}

/// #25754: the two tabs stand in the header row beside the title, as icons, over the note and the bottom buttons.
#[test]
fn the_invert_tabs_are_icon_tabs_in_the_header_row_beside_the_title() {
    let h = app_harness("invert", "rgb", 8);
    // The header's title row, named by its title: the title's text starts it.
    let title = label_rect(&h, "Invert").expect("the header's title row");
    let text = painted_title(&h, "Invert", title).expect("the title's painted text");
    let note = label_rect(&h, "No options for Invert").expect("the note");
    let (adjustment, mask) = (invert_tab(&h, "Adjustment").rect(), invert_tab(&h, "Mask").rect());
    for (name, tab) in [("Adjustment", adjustment), ("Mask", mask)] {
        assert!(tab.top() < title.bottom() && title.top() < tab.bottom(), "the {name} tab {tab:?} stands in the title's row {title:?}");
        assert!((tab.center().y - title.center().y).abs() <= 0.5, "the {name} tab {tab:?} is centred in the title's row {title:?}");
        assert!(title.left() < tab.left() && tab.right() <= title.right(), "the {name} tab {tab:?} stands in the title row {title:?}, after its start");
        assert!(text.right() <= tab.left(), "the {name} tab {tab:?} stands after the title's text {text:?}, not over it");
        assert!(tab.bottom() <= note.top(), "the {name} tab {tab:?} stands over the body's note {note:?}");
        // An icon tab is a face, not a label's width: no wider than twice its height.
        assert!(tab.width() <= tab.height() * 2.0, "the {name} tab {tab:?} is an icon's face");
    }
    assert!(adjustment.right() <= mask.left() + 0.5, "Adjustment {adjustment:?} comes before Mask {mask:?}");
    assert!(invert_tab(&h, "Adjustment").accesskit_node().is_selected() == Some(true), "the adjustment tab is selected after creation");
    assert!(invert_tab(&h, "Mask").accesskit_node().is_selected() != Some(true), "the mask tab is not");
    for action in ["Clip to layer below", "View previous state", "Reset to defaults", "Layer visibility", "Delete layer"] {
        let button = h.query_all_by_label(action).next().unwrap_or_else(|| panic!("the bottom button {action}")).rect();
        assert!(button.top() >= note.bottom(), "{action} {button:?} stays under the note {note:?}");
    }
}

/// #25754: the header's tabs take keyboard focus, and the keyboard changes the page from there.
#[test]
fn the_invert_header_tabs_take_keyboard_focus_and_change_the_page() {
    let mut h = app_harness("invert", "rgb", 8);
    invert_tab(&h, "Adjustment").focus();
    h.run_steps(2);
    assert!(invert_tab(&h, "Adjustment").accesskit_node().is_focused(), "the adjustment tab holds the keyboard focus");
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(2);
    assert!(invert_tab(&h, "Mask").accesskit_node().is_focused(), "the arrow key moves the focus to the mask tab");
    // The strip's arrows move the keyboard alone; Enter shows the tab the keyboard is on.
    assert!(invert_tab(&h, "Adjustment").accesskit_node().is_selected() == Some(true), "the arrow key leaves Adjustment selected");
    assert!(h.query_all_by_label("No options for Invert").next().is_some(), "the Adjustment page still shows after the arrow key");
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(invert_tab(&h, "Mask").accesskit_node().is_focused(), "the mask tab keeps the keyboard focus");
    assert!(invert_tab(&h, "Mask").accesskit_node().is_selected() == Some(true), "the mask tab is selected from the keyboard");
    assert!(h.query_all_by_label("Density").next().is_some(), "the Mask page shows");
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 0, "the note belongs to the Adjustment page");
}

/// #25754: the page belongs to the inspector's target, as the body's state does. The same layer shown under another
/// target opens on Adjustment, as it did while the tabs stood in the body.
#[test]
fn the_invert_page_starts_on_adjustment_under_another_inspector_target() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    // A new Invert layer made with a vector mask: the mask is targeted and Properties stays on the layer's settings.
    h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
    h.state_mut().ui.properties_layer = Some(id.0);
    h.state_mut().ui.vector_mask_target = true;
    h.run_steps(2);
    invert_tab(&h, "Mask").click();
    h.run_steps(2);
    assert!(invert_tab(&h, "Mask").accesskit_node().is_selected() == Some(true), "the mask tab is picked");
    // The layer itself targeted, no mask of it: another target of the same layer.
    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.state_mut().ui.vector_mask_target = false;
    h.run_steps(2);
    assert!(invert_tab(&h, "Adjustment").accesskit_node().is_selected() == Some(true), "another target opens on Adjustment");
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "and shows the Adjustment page");
}

/// #34495: a mask deleted while its page is open takes the tabs away and leaves the keyboard focus on the page that
/// stays; the layer's settings open on Adjustment with its next mask.
#[test]
fn an_invert_layer_whose_mask_is_deleted_on_its_page_goes_back_to_adjustment() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    invert_tab(&h, "Mask").click();
    h.run_steps(2);
    assert!(h.query_all_by_label("Density").next().is_some(), "the Mask page is open");
    invert_tab(&h, "Mask").focus();
    h.run_steps(2);
    assert!(invert_tab(&h, "Mask").accesskit_node().is_focused(), "the Mask tab holds the keyboard focus");

    h.state_mut().run("layer.layerMask.delete", json!({"layer": id.0})).unwrap();
    h.run_steps(3);
    assert_eq!(h.query_all_by_role(egui::accesskit::Role::Tab).count(), 0, "no tabs without a mask");
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "the Adjustment page shows instead of an empty one");
    assert!(h.query_all_by_role(egui::accesskit::Role::Button).any(|b| b.accesskit_node().is_focused()), "a button of the page has the focus");

    // The new mask is targeted; the layer's own thumbnail brings its settings back.
    h.state_mut().run("layer.layerMask.revealAll", json!({"layer": id.0})).unwrap();
    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.run_steps(3);
    assert!(invert_tab(&h, "Adjustment").accesskit_node().is_selected() == Some(true), "the new mask leaves the settings on Adjustment");
}

/// #34495: the Mask tab is forgotten too when the layer loses its mask while it is a kind without tabs.
#[test]
fn an_invert_layer_that_lost_its_mask_as_another_kind_opens_on_adjustment() {
    let mut h = app_harness("invert", "rgb", 8);
    let id = layer(&h).0;
    invert_tab(&h, "Mask").click();
    h.run_steps(2);
    assert!(h.query_all_by_label("Density").next().is_some(), "the Mask page is open");

    h.state_mut().run("layer.replaceAdjustment", json!({"layer": id.0, "kind": "levels"})).unwrap();
    h.run_steps(3);
    assert_eq!(h.query_all_by_role(egui::accesskit::Role::Tab).count(), 0, "Levels has no tabs");
    h.state_mut().run("layer.layerMask.delete", json!({"layer": id.0})).unwrap();
    h.run_steps(3);

    h.state_mut().run("layer.replaceAdjustment", json!({"layer": id.0, "kind": "invert"})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({"layer": id.0})).unwrap();
    // The new mask is targeted; the layer's own thumbnail brings its settings back.
    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.run_steps(3);
    assert!(invert_tab(&h, "Adjustment").accesskit_node().is_selected() == Some(true), "the layer's settings open on Adjustment");
    assert_eq!(h.query_all_by_label("No options for Invert").count(), 1, "and show the Adjustment page");
}
