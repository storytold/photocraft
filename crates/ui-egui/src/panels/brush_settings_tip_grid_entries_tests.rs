//! #28352: the tip grid of Brush Settings lists each distinct tip once, not each preset.

use super::*;
use crate::theme::AppTheme;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::paint::GrayTile;

pub(super) const TIP_SHAPE: usize = 0;
const DUAL_BRUSH: usize = 4;

pub(super) fn preset(name: &str, size: f32, tip: &TipShape) -> BrushPreset {
    let mut p = paint::presets::builtin()[0].clone();
    (p.name, p.builtin, p.group) = (name.into(), false, "Set".into());
    p.brush = BrushSettings { size, tip: tip.clone().into(), ..BrushSettings::default() };
    p
}

/// Two presets share the round 30 px tip, a third has it at another spacing. The first one's Dual Brush has a bitmap no
/// preset has as its main tip, the last one's is off.
pub(super) fn library() -> Vec<BrushPreset> {
    let bitmap = |n: u32| TipShape::Sampled(GrayTile::from_fn(12, 10, move |x, y| ((x + y) % n) as f32 / n as f32));
    let mut library = vec![
        preset("First", 30.0, &TipShape::Round),
        preset("Again", 30.0, &TipShape::Round),
        preset("Wider", 30.0, &TipShape::Round),
        preset("Leaf", 40.0, &bitmap(3)),
    ];
    library[2].brush.spacing = 0.9;
    // Hardness does not apply to a bitmap, so this is Leaf's tip.
    library.push(preset("Leaf Hardness", 40.0, &bitmap(3)));
    library[4].brush.hardness = 0.1;
    let dual = &mut library[0].brush.dual_brush;
    (dual.enabled, dual.tip, dual.size, dual.spacing) = (true, bitmap(5), 17.0, 0.6);
    library[4].brush.dual_brush.size = 99.0;
    library
}

/// The Brush Settings panel on `section`, with `library` as the presets.
pub(super) fn harness(library: Vec<BrushPreset>, section: usize) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.tool = Tool::Brush;
    app.ui.brush_section = section;
    *app.session.tools.presets = Arc::new(library);
    app.session.tools.brush.dual_brush.enabled = true;
    app.run("file.new", serde_json::json!({ "width": 16, "height": 16, "background": "white" })).unwrap();
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 900.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            (crate::panels::registry::entry("brushSettings").expect("a registered panel").body)(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The accessible names of the grid's entries, in order.
fn entries(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.root().children_recursive().filter_map(|n| n.accesskit_node().label()).filter(|l| l.ends_with(" px")).collect()
}

/// The number of History states of the open document.
fn history_len(h: &Harness<'static, Box<PhotocraftApp>>) -> usize {
    h.state().session.active().expect("a document").history.past_len()
}

/// The on/off switches of the brush's sections.
fn switches(b: &BrushSettings) -> [bool; 7] {
    [b.shape_dynamics.enabled, b.scattering.enabled, b.texture.enabled, b.dual_brush.enabled, b.color_dynamics.enabled, b.transfer.enabled, b.pose.enabled]
}

#[test]
fn the_tip_grids_list_each_tip_once_and_a_dual_tip_can_be_picked() {
    let once = ["First, 30 px", "Wider, 30 px", "Leaf, 40 px", "Sampled Brush, 17 px"];
    let mut twice = library();
    twice.extend(library());
    for (presets, section) in [(library(), TIP_SHAPE), (library(), DUAL_BRUSH), (twice, TIP_SHAPE)] {
        let h = harness(presets, section);
        assert_eq!(entries(&h), once, "section {section}");
        assert!(h.query_by_label_contains("presets").is_none(), "no group header in section {section}");
    }

    let mut h = harness(library(), TIP_SHAPE);
    h.state_mut().run("brush.presets.setCurrent", serde_json::json!({ "name": "Again" })).unwrap();
    h.run_steps(2);
    let (history, sections) = (history_len(&h), switches(&h.state().session.tools.brush));
    h.get_by_label("First, 30 px").click();
    h.run_steps(3);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Again"), "the current preset has the clicked tip and stays");
    assert_eq!(history_len(&h), history, "a tip click adds no History state");
    assert_eq!(switches(&h.state().session.tools.brush), sections, "a tip click leaves the section switches");
    h.get_by_label("Sampled Brush, 17 px").click();
    h.run_steps(3);
    assert_eq!(history_len(&h), history, "a Dual Brush tip click adds no History state");
    assert_eq!(switches(&h.state().session.tools.brush), sections, "a Dual Brush tip click leaves the section switches");
    let brush = &h.state().session.tools.brush;
    assert_eq!((brush.size, brush.spacing), (17.0, 0.6), "the tip came with its own size and spacing");
    assert!(brush.tip.bitmap().is_some() && brush.dual_brush.enabled, "the bitmap is loaded, the sections stay");
}

/// Which of the entries named `name` the grid frames, one flag each in their order.
fn framed(h: &Harness<'static, Box<PhotocraftApp>>, name: &str) -> Vec<bool> {
    h.get_all_by_label(name).map(|n| n.accesskit_node().is_selected() == Some(true)).collect()
}

/// Dual Brush tips below the least brush size load at that size, where the brush cannot tell them apart.
#[test]
fn the_tip_grid_frames_the_clicked_dual_tip_below_the_least_size() {
    let mut presets = vec![preset("Half", 0.5, &TipShape::Round), preset("Big", 30.0, &TipShape::Round), preset("Large", 40.0, &TipShape::Round)];
    for (p, size) in presets.iter_mut().skip(1).zip([0.1, 0.2]) {
        let dual = &mut p.brush.dual_brush;
        (dual.enabled, dual.tip, dual.size, dual.spacing) = (true, TipShape::Round, size, BrushSettings::default().spacing);
    }
    // The labels show whole pixels: the preset's own 0.5 px reads 1, and both Dual Brush tips read 0, 0.1 px first.
    let (own, dual) = ("Half, 1 px", "Hard Round, 0 px");
    let mut h = harness(presets, TIP_SHAPE);
    h.state_mut().run("brush.presets.setCurrent", serde_json::json!({ "name": "Half" })).unwrap();
    // The frame follows the brush's own tip (#28354), so the brush has the preset's size.
    h.state_mut().run("tools.setBrush", serde_json::json!({ "size": 0.5 })).unwrap();
    h.run_steps(2);
    assert_eq!((framed(&h, own), framed(&h, dual)), (vec![true], vec![false, false]), "the current preset's own entry comes first");

    for clicked in [1, 0, 1] {
        h.get_all_by_label(dual).nth(clicked).expect("a Dual Brush entry").click();
        h.run_steps(3);
        assert_eq!(h.state().session.tools.brush.size, 0.5);
        assert_eq!((framed(&h, own), framed(&h, dual)), (vec![false], vec![clicked == 0, clicked == 1]), "a click on entry {clicked}");
    }

    for size in [12.0, 0.5] {
        h.state_mut().run("tools.setBrush", serde_json::json!({ "size": size })).unwrap();
        h.run_steps(2);
    }
    assert_eq!((framed(&h, own), framed(&h, dual)), (vec![true], vec![false, false]), "the click is forgotten once the brush has another tip");
}
