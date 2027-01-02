//! #25888, #27651: a Posterize layer's Properties are headed "Posterize" with Adjustment and Mask icon tabs in the
//! header row, and its row reads "Levels" (no colon) with the field on the label's row and the slider under it.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use serde_json::json;

use super::{app_harness, label_rect, layer};

type H = egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>;

fn tab_count(h: &H, name: &str) -> usize {
    h.query_all_by_role(Role::Tab).filter(|tab| tab.accesskit_node().label().as_deref() == Some(name)).count()
}

fn posterize_tab<'a>(h: &'a H, name: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::Tab)
        .find(|tab| tab.accesskit_node().label().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the {name} tab of the Posterize Properties"))
}

fn click_tab(h: &mut H, name: &str) {
    posterize_tab(h, name).click();
    h.run_steps(2);
}

/// Whether the Posterize controls show: the "Levels" number field (without a colon).
fn levels_field(h: &H) -> Option<egui::Rect> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with("Levels") && !l.starts_with("Levels:")))
        .map(|n| n.rect())
}

/// The bounds of the title's painted text in the header's title `row`: the row's node spans the whole row, so only
/// the painted glyphs say where the title ends.
fn painted_title(h: &H, title: &str, row: egui::Rect) -> Option<egui::Rect> {
    fn walk(shape: &egui::Shape, title: &str, row: egui::Rect, out: &mut Option<egui::Rect>) {
        match shape {
            egui::Shape::Text(text) => {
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

/// The header's title row (`TitleRow` exposes `Role::Heading`).
fn header_title_rect(h: &H, title: &str) -> Option<egui::Rect> {
    h.query_all_by_role(Role::Heading).find(|n| n.accesskit_node().label().as_deref() == Some(title)).map(|n| n.rect())
}

#[test]
fn the_header_shows_the_kind_and_both_icon_tabs_in_the_header_row() {
    let h = app_harness("posterize", "rgb", 8);
    let st = h.state().session.active().unwrap();
    let name = st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone();
    assert_ne!(name, "Posterize", "the layer's name differs from its kind's");
    let title = header_title_rect(&h, "Posterize").expect("the header's title row");
    assert!(label_rect(&h, &name).is_none(), "the header does not show the layer's name {name:?}");
    let text = painted_title(&h, "Posterize", title).expect("the title's painted text");
    let levels = label_rect(&h, "Levels").expect("the Levels row");
    assert_eq!(tab_count(&h, "Adjustment"), 1, "one Adjustment tab");
    assert_eq!(tab_count(&h, "Mask"), 1, "one Mask tab");
    let (adjustment, mask) = (posterize_tab(&h, "Adjustment").rect(), posterize_tab(&h, "Mask").rect());
    for (tab_name, tab) in [("Adjustment", adjustment), ("Mask", mask)] {
        assert!(tab.top() < title.bottom() && title.top() < tab.bottom(), "the {tab_name} tab {tab:?} stands in the title's row {title:?}");
        assert!((tab.center().y - title.center().y).abs() <= 0.5, "the {tab_name} tab {tab:?} is centred in the title's row {title:?}");
        assert!(title.left() < tab.left() && tab.right() <= title.right(), "the {tab_name} tab {tab:?} stands in the title row {title:?}");
        assert!(text.right() <= tab.left(), "the {tab_name} tab {tab:?} does not overlap the title's text {text:?}");
        assert!(tab.bottom() <= levels.top(), "the {tab_name} tab {tab:?} stands above the body's Levels row {levels:?}");
        assert!(tab.width() <= tab.height() * 2.0, "the {tab_name} tab {tab:?} is an icon's face");
    }
    assert!(adjustment.right() <= mask.left() + 0.5, "Adjustment {adjustment:?} comes before Mask {mask:?}");
    assert_eq!(posterize_tab(&h, "Adjustment").accesskit_node().is_selected(), Some(true), "the adjustment tab is selected after creation");
    assert_ne!(posterize_tab(&h, "Mask").accesskit_node().is_selected(), Some(true), "the mask tab is not");
    assert!(levels_field(&h).is_some(), "a new Posterize layer opens on its Adjustment page");
}

/// A new Posterize layer keeps its Adjustment page even when its vector mask is the target, as creation can leave it;
/// once the layer is no longer the new one, the targeted vector mask takes the page.
#[test]
fn a_new_posterize_layer_opens_on_adjustment_before_an_explicit_mask_target() {
    let shows_posterize = |new: bool| {
        let mut h = app_harness("posterize", "rgb", 8);
        let id = layer(&h).0;
        h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
        h.state_mut().ui.properties_layer = new.then_some(id.0);
        h.state_mut().ui.vector_mask_target = true;
        h.run_steps(2);
        levels_field(&h).is_some()
    };
    assert!(shows_posterize(true), "a new Posterize layer shows its Adjustment page");
    assert!(!shows_posterize(false), "a targeted vector mask takes the page from a layer that is not new");
}

#[test]
fn the_mask_tab_shows_the_mask_and_adjustment_brings_posterize_back() {
    let mut h = app_harness("posterize", "rgb", 8);
    click_tab(&mut h, "Mask");
    assert!(h.query_all_by_label("Density").next().is_some(), "the Mask tab shows the mask's Density");
    assert!(h.query_all_by_label("Feather").next().is_some(), "the Mask tab shows the mask's Feather");
    assert!(levels_field(&h).is_none(), "the Posterize controls give way to the mask's");
    click_tab(&mut h, "Adjustment");
    assert!(levels_field(&h).is_some(), "the Adjustment tab shows the Posterize controls again");
}

#[test]
fn the_row_reads_levels_with_its_field_on_the_row_and_the_slider_under_it() {
    let h = app_harness("posterize", "rgb", 8);
    assert!(label_rect(&h, "Levels:").is_none(), "no colon on the Posterize Levels label");
    let caption = label_rect(&h, "Levels").expect("the row reads Levels");
    let field = levels_field(&h).expect("the Levels field");
    assert!(field.top() < caption.bottom() && field.bottom() > caption.top(), "the field {field:?} is on the caption's row {caption:?}");
    assert!(field.left() > caption.right(), "the field {field:?} is right of the caption {caption:?}");
    let slider = h.query_all_by_role(Role::Slider).map(|n| n.rect()).find(|r| r.top() >= caption.bottom() - 1.0).expect("a slider under the row");
    assert!(slider.top() >= field.bottom() - 1.0, "the slider {slider:?} is under the field {field:?}");
}

/// The Levels adjustment keeps its own word: its Properties show no "Levels:" caption.
#[test]
fn the_levels_layer_keeps_its_words() {
    let h = app_harness("levels", "rgb", 8);
    assert!(label_rect(&h, "Levels:").is_none(), "Levels does not take a colon caption");
}

#[test]
fn the_tabs_switch_by_keyboard() {
    let mut h = app_harness("posterize", "rgb", 8);
    posterize_tab(&h, "Adjustment").focus();
    h.run_steps(2);
    assert!(posterize_tab(&h, "Adjustment").accesskit_node().is_focused(), "the adjustment tab holds keyboard focus");
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(2);
    assert!(posterize_tab(&h, "Mask").accesskit_node().is_focused(), "ArrowRight moves keyboard focus to the mask tab");
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(posterize_tab(&h, "Mask").accesskit_node().is_focused(), "the mask tab keeps keyboard focus");
    assert_eq!(posterize_tab(&h, "Mask").accesskit_node().is_selected(), Some(true), "the mask tab is selected from the keyboard");
    assert!(h.query_all_by_label("Density").next().is_some(), "the keyboard reached and opened the Mask tab");
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(2);
    assert!(posterize_tab(&h, "Adjustment").accesskit_node().is_focused(), "ArrowLeft moves keyboard focus back to Adjustment");
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert_eq!(posterize_tab(&h, "Adjustment").accesskit_node().is_selected(), Some(true), "the adjustment tab is selected again");
    assert!(levels_field(&h).is_some(), "the keyboard brought the Adjustment tab back");
}

#[test]
fn posterize_header_tabs_use_translated_accessible_names() {
    let lang = crate::i18n::fixture_lang("fr", "\tPosterize\tPostérisation\n\tAdjustment\tRéglage\n\tMask\tMasque\n");
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 96, "height": 64, "mode": "rgb", "depth": 8})).unwrap();
    session.execute("layer.newAdjustmentLayer.posterize", json!({})).unwrap();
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
    assert!(label_rect(&h, "Postérisation").is_some(), "the Posterize header title is translated");
    assert_eq!(tab_count(&h, "Réglage"), 1, "the Adjustment tab uses the translated accessible name");
    assert_eq!(tab_count(&h, "Masque"), 1, "the Mask tab uses the translated accessible name");
}
