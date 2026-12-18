//! #18509: in Indexed Color and Bitmap documents the Art History Brush's Mode list reads
//! "Threshold" in place of "Normal" and enables only the rows the reference application enables
//! there: Threshold alone in Indexed Color; Threshold, Darken and Lighten in Bitmap. The other rows
//! are disabled (reported disabled by the accessibility tree, and a click on one picks nothing).
//! RGB, Grayscale, CMYK and Lab keep "Normal" as the first row.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::BlendMode;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Art History Brush's options bar over an 8-bit document of `mode`. `file.new` has no Indexed
/// mode, so Indexed Color and Bitmap documents start as Grayscale and convert through their own
/// commands, as a user would. The tall window keeps the whole Mode list on screen.
fn bar(mode: &str) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let create = if matches!(mode, "indexed" | "bitmap") { "grayscale" } else { mode };
    app.run("file.new", json!({"width": 64, "height": 48, "mode": create, "depth": 8})).unwrap();
    match mode {
        "indexed" => {
            app.run("image.mode.indexedColor", json!({})).unwrap();
        }
        "bitmap" => {
            app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        }
        _ => {}
    }
    app.ui.tool = Tool::ArtHistoryBrush;
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1800.0, 1600.0)).with_context(ctx).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

fn mode_combo(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Mode")).expect("the Mode dropdown")
}

/// The rows the measured list names. The first row is looked up by its label separately.
const ROWS: [&str; 6] = ["Darken", "Lighten", "Hue", "Saturation", "Color", "Luminosity"];

/// Whether the open list's row `label` reports disabled. The colour rows sit below the popup's
/// fold: scroll the open list with the wheel over one of its visible rows to bring them in.
fn disabled_row(h: &mut H, label: &str) -> bool {
    if let Some(node) = h.query_all_by_label(label).find(|n| n.accesskit_node().role() != Role::ComboBox) {
        return node.accesskit_node().is_disabled();
    }
    let at = h.query_all_by_label("Darken").next().expect("a visible row of the list").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -30.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    h.get_by_label(label).accesskit_node().is_disabled()
}

fn open(h: &mut H) {
    mode_combo(h).click();
    h.run_steps(3);
}

/// The open list's first-row label ("Normal" or "Threshold", whichever the list shows) and the
/// labels of the measured rows it reports enabled.
fn open_list(mode: &str) -> (&'static str, bool, Vec<&'static str>) {
    let mut h = bar(mode);
    open(&mut h);
    let first = ["Threshold", "Normal"]
        .into_iter()
        .find(|l| h.query_all_by_label(l).any(|n| n.accesskit_node().role() != Role::ComboBox))
        .expect("the first row reads Threshold or Normal");
    let first_disabled = h.query_all_by_label(first).find(|n| n.accesskit_node().role() != Role::ComboBox).unwrap().accesskit_node().is_disabled();
    let enabled = ROWS.into_iter().filter(|l| !disabled_row(&mut h, l)).collect();
    (first, first_disabled, enabled)
}

#[test]
fn indexed_reads_threshold_and_enables_only_it() {
    let (first, first_disabled, enabled) = open_list("indexed");
    assert_eq!(first, "Threshold", "the first row is relabelled");
    assert!(!first_disabled, "Threshold can be picked");
    assert!(enabled.is_empty(), "only Threshold is enabled in Indexed Color: {enabled:?}");
}

#[test]
fn bitmap_reads_threshold_and_enables_darken_and_lighten() {
    let (first, first_disabled, enabled) = open_list("bitmap");
    assert_eq!(first, "Threshold", "the first row is relabelled");
    assert!(!first_disabled, "Threshold can be picked");
    assert_eq!(enabled, ["Darken", "Lighten"], "Bitmap enables Threshold, Darken and Lighten");
}

/// Neighbours: the measured 8-bit modes keep "Normal" as the first row (their own greying, #18329,
/// is unchanged and tested there).
#[test]
fn rgb_grayscale_cmyk_and_lab_keep_normal_first() {
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        let (first, first_disabled, _) = open_list(mode);
        assert_eq!(first, "Normal", "{mode}");
        assert!(!first_disabled, "{mode}: Normal can be picked");
    }
}

/// The closed dropdown reads "Threshold" for the stored Normal, and the stored mode stays `Normal`.
#[test]
fn the_closed_bar_reads_threshold_over_a_stored_normal() {
    for mode in ["indexed", "bitmap"] {
        let h = bar(mode);
        assert_eq!(mode_combo(&h).accesskit_node().value().as_deref(), Some("Threshold"), "{mode}");
        assert_eq!(h.state().session.tools.brush.mode, BlendMode::Normal, "{mode}: the stored mode reads normal");
    }
}

/// A disabled row is not only drawn lighter: a click on it picks nothing. In Bitmap an enabled row
/// is picked.
#[test]
fn a_disabled_row_cannot_be_picked_and_an_enabled_one_can() {
    let mut h = bar("indexed");
    open(&mut h);
    assert!(disabled_row(&mut h, "Darken"));
    h.query_all_by_label("Darken").find(|n| n.accesskit_node().role() != Role::ComboBox).unwrap().click();
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.mode, BlendMode::Normal, "Indexed: Darken is not picked");

    let mut h = bar("bitmap");
    open(&mut h);
    assert!(!disabled_row(&mut h, "Darken"));
    h.query_all_by_label("Darken").find(|n| n.accesskit_node().role() != Role::ComboBox).unwrap().click();
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.mode, BlendMode::Darken, "Bitmap: Darken is picked");
}
