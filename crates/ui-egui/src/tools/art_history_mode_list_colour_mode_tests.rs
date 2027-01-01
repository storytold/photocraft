//! #18329: the Art History Brush has its Mode list in the options bar, and that list greys rows by
//! the active document's colour mode, as measured in the reference application: in an 8-bit
//! Grayscale document Hue, Saturation, Color and Luminosity are shown disabled (and reported
//! disabled by the accessibility tree) while Darken and Lighten stay enabled; in a Lab document
//! Darken and Lighten are disabled and the other rows stay enabled; RGB and CMYK keep every row.
//! While a row the list greys is stored, the bar reads "Normal" and the stored mode is kept.
//! Indexed Color and Bitmap documents have their own measured list (#18509,
//! `panels/art_history_mode_threshold_tests.rs`); the unmeasured depths keep no Mode list.

use craft::ui::patterns::blend_keys::BlendShortcut;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::BlendMode;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of `app`. The tall window keeps the whole Mode list on screen: the popup renders
/// the rows that fit, and the colour-mode rows sit at its end.
fn bar_in(app: Box<PhotocraftApp>) -> H {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1800.0, 1600.0)).with_context(ctx).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// The options bar with `tool` active over a document of `mode` and `depth`. `file.new` has no
/// Indexed mode and wants 1 bit for Bitmap, so both documents go through their own commands.
fn bar(tool: Tool, mode: &str, depth: u64) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let create = if matches!(mode, "indexed" | "bitmap") { "grayscale" } else { mode };
    app.run("file.new", json!({"width": 64, "height": 48, "mode": create, "depth": depth})).unwrap();
    match mode {
        "indexed" => {
            app.run("image.mode.indexedColor", json!({})).unwrap();
        }
        "bitmap" => {
            app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        }
        _ => {}
    }
    app.ui.tool = tool;
    bar_in(app)
}

/// The bar's Mode dropdown, or `None` when the bar has none.
fn mode_combo(h: &H) -> Option<egui_kittest::Node<'_>> {
    h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Mode"))
}

/// The rows the measured table names, plus neighbours: the list is long, so these are the rows the
/// rule speaks about and the ones it must leave alone.
const ROWS: [&str; 9] = ["Normal", "Dissolve", "Darken", "Multiply", "Lighten", "Hue", "Saturation", "Color", "Luminosity"];

/// The open list's rows for `tool` in a document of `mode` and `depth`, with each row's label and
/// whether the accessibility tree reports it disabled.
fn open_list(tool: Tool, mode: &str) -> Vec<(&'static str, bool)> {
    open_list_at(&mut bar(tool, mode, 8))
}

/// The open list of an existing harness; afterwards the list is closed again, so the next
/// `open_list_at` or mode change starts from a clean state.
fn open_list_at(h: &mut H) -> Vec<(&'static str, bool)> {
    mode_combo(h).expect("the Mode dropdown").click();
    h.run_steps(3);
    let rows = ROWS.iter().map(|l| (*l, disabled_row(h, l))).collect();
    h.key_press(egui::Key::Escape);
    h.run_steps(1);
    rows
}

/// Whether the open list's row `label` reports disabled in the accessibility tree. The popup
/// renders only the rows that fit its height; for a row below that fold, scroll the open list
/// with the wheel over one of its visible rows. Afterwards the list is open with the row shown.
fn disabled_row(h: &mut H, label: &str) -> bool {
    if let Some(node) = h.query_all_by_label(label).next() {
        return node.accesskit_node().is_disabled();
    }
    let at = h.query_all_by_label("Multiply").next().expect("a visible row of the list").rect().center();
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

fn greyed(labels: &[(&'static str, bool)]) -> Vec<&'static str> {
    labels.iter().filter(|(_, disabled)| *disabled).map(|(l, _)| *l).collect()
}

#[test]
fn grayscale_greys_the_four_colour_modes_and_keeps_darken_and_lighten() {
    let list = open_list(Tool::ArtHistoryBrush, "grayscale");
    assert_eq!(greyed(&list), ["Hue", "Saturation", "Color", "Luminosity"], "the four colour modes only");
    let enabled = list.iter().filter(|(_, disabled)| !disabled).map(|(l, _)| *l).collect::<Vec<_>>();
    assert!(enabled.contains(&"Darken") && enabled.contains(&"Lighten"), "Darken and Lighten stay enabled: {enabled:?}");
}

#[test]
fn lab_greys_darken_and_lighten_and_keeps_the_other_rows() {
    let list = open_list(Tool::ArtHistoryBrush, "lab");
    assert_eq!(greyed(&list), ["Darken", "Lighten"], "Darken and Lighten only");
    let enabled = list.iter().filter(|(_, disabled)| !disabled).map(|(l, _)| *l).collect::<Vec<_>>();
    assert!(enabled.contains(&"Hue") && enabled.contains(&"Luminosity") && enabled.contains(&"Normal"), "the other rows stay enabled: {enabled:?}");
}

#[test]
fn rgb_and_cmyk_keep_every_entry_enabled() {
    for mode in ["rgb", "cmyk"] {
        let list = open_list(Tool::ArtHistoryBrush, mode);
        assert!(greyed(&list).is_empty(), "{mode}: {:?}", greyed(&list));
    }
}

#[test]
fn a_greyed_row_cannot_be_clicked() {
    let mut h = bar(Tool::ArtHistoryBrush, "grayscale", 8);
    mode_combo(&h).expect("the Mode dropdown").click();
    h.run_steps(3);
    assert!(disabled_row(&mut h, "Luminosity"), "Luminosity is greyed in Grayscale");
    h.get_by_label("Luminosity").click();
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.mode, BlendMode::Normal, "a greyed row is not picked");
}

/// The four modes are greyed in Grayscale but storable (a script stores one): the bar reads
/// "Normal" while the stored mode is kept, as measured.
#[test]
fn the_bar_reads_normal_while_a_greyed_mode_is_stored() {
    for mode in [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48, "mode": "grayscale", "depth": 8})).unwrap();
        // The bar keeps one brush per tool: pick the tool, let the brush swap land on it, then
        // store its mode — a swap on the first frame would otherwise start a fresh Normal brush.
        app.ui.tool = Tool::ArtHistoryBrush;
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"brush": {"mode": mode}})).unwrap();
        assert_eq!(app.session.tools.brush.mode, mode, "the command stores the mode as given");
        let h = bar_in(app);
        let combo = mode_combo(&h).expect("the Mode dropdown");
        assert_eq!(combo.accesskit_node().value().as_deref(), Some("Normal"), "{mode:?} stored in Grayscale shows the mode the tool paints with");
        assert_eq!(h.state().session.tools.brush.mode, mode, "the stored mode reads back as stored");
    }
}

/// The same for a Lab document: a stored Darken shows the mode the tool can use there.
#[test]
fn a_stored_lab_darken_reads_normal_too() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "mode": "lab", "depth": 8})).unwrap();
    app.ui.tool = Tool::ArtHistoryBrush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"mode": BlendMode::Darken}})).unwrap();
    assert_eq!(app.session.tools.brush.mode, BlendMode::Darken, "the command stores the mode as given");
    let h = bar_in(app);
    assert_eq!(mode_combo(&h).expect("the Mode dropdown").accesskit_node().value().as_deref(), Some("Normal"));
    assert_eq!(h.state().session.tools.brush.mode, BlendMode::Darken, "the stored mode is kept");
}

/// Documents of an unmeasured depth keep the Art History Brush bar as it is today: no Mode list.
/// (Indexed Color and Bitmap got their measured list in #18509.)
#[test]
fn other_depths_keep_no_mode_list() {
    for (mode, depth) in [("grayscale", 16), ("rgb", 16), ("rgb", 32)] {
        let h = bar(Tool::ArtHistoryBrush, mode, depth);
        assert!(mode_combo(&h).is_none(), "{mode} {depth}: no Mode list, as today");
    }
}

/// Neighbours: another tool's Mode list is unchanged by this rule. The History Brush in the same
/// Grayscale document keeps every row enabled (its own rule only greys in Indexed and Bitmap), and
/// the Clone Stamp's list is untouched too.
#[test]
fn other_tools_keep_their_own_mode_lists() {
    for tool in [Tool::HistoryBrush, Tool::CloneStamp] {
        let list = open_list(tool, "grayscale");
        assert!(greyed(&list).is_empty(), "{tool:?} in Grayscale keeps every row enabled: {:?}", greyed(&list));
    }
    let list = open_list(Tool::HistoryBrush, "lab");
    assert!(greyed(&list).is_empty(), "{:?} in Lab is unchanged: {:?}", Tool::HistoryBrush, greyed(&list));
}

/// The brush's Mode list is the Art History Brush's own: the list an 8-bit Grayscale document gets
/// for the Healing Brush still greys nothing, and the Art History Brush's rows follow the document
/// when the bar is redrawn after a colour-mode change.
#[test]
fn the_rule_follows_the_document_after_a_mode_change() {
    let mut h = bar(Tool::ArtHistoryBrush, "rgb", 8);
    assert!(greyed(&open_list_at(&mut h)).is_empty(), "RGB starts with every row enabled");
    h.state_mut().run("image.mode.grayscale", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(greyed(&open_list_at(&mut h)), ["Hue", "Saturation", "Color", "Luminosity"], "the same bar greys after the document turns Grayscale");
}

/// A canvas stroke with `mode` picked in the bar, in an 8-bit document of `colour`: the active layer
/// is filled blue over a red history source. Returns the layer's row through the stroke, before and
/// after, and the open alerts.
fn bar_stroke(colour: &str, mode: BlendMode) -> (Vec<[f32; 4]>, Vec<[f32; 4]>, Vec<String>) {
    use crate::tools::brush_refusal::brush_refusal_alert_tests::{alerts, stroke};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "mode": colour, "depth": 8})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("edit.fill", json!({"color": "#1e1edc"})).unwrap();
    app.run("history.setSource", json!({"state": 2})).unwrap();
    app.ui.tool = Tool::ArtHistoryBrush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"mode": mode}})).unwrap();
    app.sync_views();
    let row = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        (0..64).map(|x| surface.rgba(x, 32)).collect::<Vec<_>>()
    };
    let before = row(&app);
    stroke(&mut app);
    // Every press paints its own random strokes (#31194): the stroke the canvas sent, run again
    // with one seed, so two calls differ by their mode alone.
    let (id, mut sent) = app.session.journal.last().cloned().unwrap();
    assert_eq!(id, "paint.artHistoryBrush");
    sent["seed"] = json!(1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(row(&app), before, "the undo takes the canvas stroke back");
    app.run("paint.artHistoryBrush", sent).unwrap();
    let after = row(&app);
    (before, after, alerts(&app))
}

fn distance(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).map(|(p, q)| p.iter().zip(q).map(|(x, y)| (x - y).abs()).sum::<f32>()).sum()
}

/// The mode picked in the bar reaches the stroke: in a Lab document Hue paints on the document's
/// own channels (#18330), so it leaves other pixels than a Normal stroke from the same source.
#[test]
fn a_canvas_stroke_paints_with_the_mode_the_bar_holds() {
    let (before, normal, alerts) = bar_stroke("lab", BlendMode::Normal);
    assert!(alerts.is_empty(), "{alerts:?}");
    assert!(distance(&before, &normal) > 0.1, "the Normal stroke paints");
    let (_, hue, alerts) = bar_stroke("lab", BlendMode::Hue);
    assert!(alerts.is_empty(), "{alerts:?}");
    assert!(distance(&normal, &hue) > 0.1, "a Hue stroke differs from a Normal one");
}

/// In Grayscale the greyed modes paint as Normal from the canvas too.
#[test]
fn a_grayscale_canvas_stroke_with_a_greyed_mode_paints_as_normal() {
    let (before, normal, _) = bar_stroke("grayscale", BlendMode::Normal);
    assert!(distance(&before, &normal) > 0.1, "the Normal stroke paints");
    let (_, luminosity, alerts) = bar_stroke("grayscale", BlendMode::Luminosity);
    assert!(alerts.is_empty(), "{alerts:?}");
    assert_eq!(luminosity, normal, "Luminosity in Grayscale paints as Normal");
}

/// The ⇧⌥ mode letters keep their distance from this tool: whether they skip the greyed rows is not
/// measured, so the stored mode stays as it is today. Another tool's letters still set its mode.
#[test]
fn the_mode_letters_pick_no_row_for_this_tool() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "mode": "grayscale", "depth": 8})).unwrap();
    for tool in [Tool::ArtHistoryBrush, Tool::CloneStamp] {
        app.ui.tool = tool;
        let taken = crate::blend_keys::fired(&mut app, &crate::blend_keys::test_fired(BlendShortcut::Multiply.into()));
        assert!(taken, "{tool:?}: the letter is taken, not passed to the tool keys");
        match tool {
            Tool::ArtHistoryBrush => assert_eq!(app.session.tools.brush.mode, BlendMode::Normal, "{tool:?} picks no row"),
            _ => assert_eq!(app.session.tools.brush.mode, BlendMode::Multiply, "{tool:?} still sets its own mode"),
        }
    }
}
