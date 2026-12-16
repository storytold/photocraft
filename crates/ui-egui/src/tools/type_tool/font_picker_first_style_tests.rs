//! #17344: a family row clicked in the options bar's font popup applies that family's first listed style (the first
//! row under its chevron), not the current style name; a style row applies its own style; a typed family name keeps
//! the current style. Each pick is one history step.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

/// Frames a harness may take to settle: opening the list loads the rows' samples over several passes.
const SETTLE_STEPS: u64 = 64;

/// The family the tests pick, and a style it lists that is not its first: the layer starts in this style name, which
/// a family pick that keeps the current style would carry over.
const FAMILY: &str = "Inter";
const KEPT: &str = "SemiBold";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar over a type layer in JetBrains Mono `KEPT`.
fn bar_harness() -> H {
    Harness::builder().with_size(vec2(1600.0, 1000.0)).with_max_steps(SETTLE_STEPS).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.run("type.create", json!({"text": "Hello World", "font": "JetBrains Mono", "fontStyle": KEPT, "size": 18})).unwrap();
        app.ui.tool = crate::state::Tool::Type;
        app.sync_views();
        app
    })
}

fn field(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_label("Font family").next().expect("the family field")
}

/// The layer's family and style name.
fn face(app: &PhotocraftApp) -> (String, String) {
    let st = app.session.active().unwrap();
    let photocraft_doc::LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("type layer") };
    let style = &t.char_runs()[0].style;
    (style.font_family.clone(), crate::type_tool::selected_style(style))
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The popup's family and style rows of `FAMILY`, top to bottom, with their tops.
fn popup_rows(h: &H) -> Vec<(f32, String)> {
    let families = crate::type_tool::families();
    let styles = crate::type_tool::styles(FAMILY);
    let mut rows: Vec<(f32, String)> = h
        .query_all_by_role(Role::TreeItem)
        .filter_map(|node| node.accesskit_node().label().map(|label| (node.rect().top(), label.to_string())))
        .filter(|(_, label)| families.contains(label) || styles.contains(label))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows
}

/// Opens the popup, expands `FAMILY`'s chevron and scrolls its row to the top of the list, so the rows under it show
/// whatever fonts the machine lists above it; returns its style rows in the order the popup lists them, top to bottom.
/// The popup stays open with the family expanded.
fn open_family_styles(h: &mut H) -> Vec<String> {
    field(h).click();
    h.run();
    h.get_by_label(&format!("Expand {FAMILY}")).click();
    h.run();
    let rows = popup_rows(h);
    let top = rows.first().expect("the popup's rows").0;
    let at = rows.iter().find(|(_, label)| label == FAMILY).expect("the family's row").0;
    h.get_by_role_and_label(Role::TreeItem, FAMILY).hover();
    h.run();
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, top - at),
        phase: egui::TouchPhase::Move,
        modifiers: Default::default(),
    });
    h.run();
    let names = crate::type_tool::styles(FAMILY);
    let rows = popup_rows(h);
    let at = rows.iter().position(|(_, label)| label == FAMILY).expect("the family's row");
    rows.into_iter().skip(at + 1).map(|(_, label)| label).take_while(|label| names.contains(label)).collect()
}

#[test]
fn a_family_row_click_applies_the_familys_first_listed_style_as_one_step() {
    let mut h = bar_harness();
    h.run_steps(8);
    let before = history_len(h.state());
    let listed = open_family_styles(&mut h);
    assert!(listed.len() > 1, "{FAMILY} lists several styles: {listed:?}");
    assert!(listed.iter().skip(1).any(|style| style == KEPT), "{KEPT} is one of {FAMILY}'s styles, but not its first: {listed:?}");
    assert_eq!(history_len(h.state()), before, "opening and expanding the popup adds no history");
    h.get_by_role_and_label(Role::TreeItem, FAMILY).click();
    h.run();
    h.run_steps(4);
    assert_eq!(face(h.state()), (FAMILY.to_owned(), listed[0].clone()), "the first style under the chevron, not the kept {KEPT}");
    assert_eq!(history_len(h.state()), before + 1, "the pick is one history step");
}

#[test]
fn a_style_row_under_the_chevron_still_applies_that_style() {
    let mut h = bar_harness();
    h.run_steps(8);
    let before = history_len(h.state());
    let listed = open_family_styles(&mut h);
    // A style that is neither the first listed nor the layer's own, so neither other rule could give it.
    let style = listed.iter().skip(1).find(|style| *style != KEPT).cloned().expect("a third listed style");
    h.get_by_role_and_label(Role::TreeItem, &style).click();
    h.run();
    h.run_steps(4);
    assert_eq!(face(h.state()), (FAMILY.to_owned(), style));
    assert_eq!(history_len(h.state()), before + 1, "the pick is one history step");
}

/// Not measured in the reference application, so it keeps today's behaviour: a family name typed into the field and
/// committed with Enter changes only the family, and the layer keeps its style name.
#[test]
fn a_typed_family_name_keeps_the_current_style() {
    let mut h = bar_harness();
    h.run_steps(8);
    let before = history_len(h.state());
    field(&h).click();
    h.run();
    field(&h).type_text(FAMILY);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.run_steps(4);
    assert_eq!(face(h.state()), (FAMILY.to_owned(), KEPT.to_owned()), "the typed family keeps the style");
    assert_eq!(history_len(h.state()), before + 1, "the pick is one history step");
}
